// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the three-panel mask's compiled asset: its hashes, counts and
//! ranges. The generator is not run here (Python is not on every runner);
//! the hashes tie the table to the generator's text, and
//! `assets/covers/health-mask/SOURCES.md` records the manual runs.

use super::maps::{ALBEDO, ALBEDO_RANGE, DETAIL, HORIZON, MAP_SIZE};
use super::mesh::{CORDS, NORMALS, POSITIONS, TANGENTS, TRIANGLE_COUNT, TRIANGLES, VERTEX_COUNT};
use super::{MAP_COORDS, OCCLUSION};
use crate::{MaskShape, MaskTestPoints};
use garim_core::{FacePose, FrameSize, project};
use sha2::{Digest, Sha256};

// The only copy of the asset's hashes; SOURCES.md points here. Text files
// are hashed with LF line ends (a Windows checkout may turn them to CRLF);
// the canonical face is hashed as bytes (`.gitattributes` keeps
// `assets/covers/**` unconverted).
const MESH_RS_SHA256: &str = "022ede3d9e2757ab74a8cb63979a4424de428f7976a183ab57d5b2c8dd60d6b7";
const GENERATOR_PY_SHA256: &str =
    "b80ef38c7cf8bdae44f90a9bc089a76eedb8815e13ba6f787453bbc60b3d424d";
const CANONICAL_PBTXT_SHA256: &str =
    "55ca7c4c7bf195673b9d12a1b5d49d4b9c82b5ade8fed4b565496590866e359d";

// The frozen mesh's four arrays, each as the generator's binary output
// holds it (little-endian, without the 8-byte header of counts).
const POSITIONS_SHA256: &str = "06c4694f675726e37a6ce6bae9d60354c72e8773727a4dfba602fbe5e85822d5";
const NORMALS_SHA256: &str = "ad626e264d2bf95a06f624e909b5a8af8f2737cd8c1835fea8f708a1ef4d433a";
const TANGENTS_SHA256: &str = "b197dfc4d57b0c6eb2abffcc80023a9ce45aad6d064aa710fa5d67e6998e4514";
const TRIANGLES_SHA256: &str = "5859a457801384efa2f5ba3df97eab4c980dfda666bd2422f7b888f17e45fe3a";

const MESH_RS: &str = include_str!("mesh.rs");
const GENERATOR_PY: &str = include_str!("../../tools/three_panel_maskgen.py");
const CANONICAL_PBTXT: &[u8] = include_bytes!(
    "../../../../assets/covers/health-mask/geometry_pipeline_metadata_landmarks.pbtxt"
);

fn sha256_hex(bytes: &[u8]) -> String {
    <[u8; 32]>::from(Sha256::digest(bytes))
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The text read by lines and joined with LF, so CRLF and LF checkouts hash
/// alike.
fn with_lf(text: &str) -> String {
    text.lines().flat_map(|line| [line, "\n"]).collect()
}

fn vectors_le(vectors: &[[f32; 3]]) -> Vec<u8> {
    vectors
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

#[test]
fn the_committed_asset_has_the_pinned_hashes() {
    let got = [
        ("mesh.rs", sha256_hex(with_lf(MESH_RS).as_bytes())),
        (
            "three_panel_maskgen.py",
            sha256_hex(with_lf(GENERATOR_PY).as_bytes()),
        ),
        ("canonical pbtxt", sha256_hex(CANONICAL_PBTXT)),
    ];
    let want = [
        ("mesh.rs", MESH_RS_SHA256),
        ("three_panel_maskgen.py", GENERATOR_PY_SHA256),
        ("canonical pbtxt", CANONICAL_PBTXT_SHA256),
    ];
    assert_eq!(got, want.map(|(n, h)| (n, h.to_owned())));
}

#[test]
fn the_four_arrays_are_the_frozen_mesh() {
    let triangles: Vec<u8> = TRIANGLES
        .iter()
        .flatten()
        .flat_map(|i| i.to_le_bytes())
        .collect();
    let got = [
        sha256_hex(&vectors_le(&POSITIONS)),
        sha256_hex(&vectors_le(&NORMALS)),
        sha256_hex(&vectors_le(&TANGENTS)),
        sha256_hex(&triangles),
    ];
    let want = [
        POSITIONS_SHA256,
        NORMALS_SHA256,
        TANGENTS_SHA256,
        TRIANGLES_SHA256,
    ];
    assert_eq!(got, want.map(str::to_owned));
}

#[test]
fn the_mesh_has_768_vertices_and_1252_triangles() {
    assert_eq!((VERTEX_COUNT, TRIANGLE_COUNT), (768, 1252));
}

// The trust test's caps, written out again so a change of either side is
// seen here at build time; `MaskShape::new` checks them too. The indices are
// u16, so the vertices must also fit below 65,536, which 4,096 does.
const _: () = assert!(VERTEX_COUNT <= 4096 && TRIANGLE_COUNT <= 8192);

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[test]
fn every_triangle_names_an_existing_vertex() {
    assert!(
        TRIANGLES
            .iter()
            .flatten()
            .all(|&i| usize::from(i) < VERTEX_COUNT)
    );
}

// The smallest triangle of the committed mesh is 1.8e-5 cm^2 (a sliver at
// a seam); 1e-5 cm^2 (a square of 0.03 mm), the dental mesh's bound, would
// be one no rasteriser could draw.
#[test]
fn no_triangle_is_degenerate_in_the_canonical_frame() {
    for t in TRIANGLES {
        let [a, b, c] = t.map(|i| POSITIONS[usize::from(i)]);
        let n = cross(sub(b, a), sub(c, a));
        assert!(dot(n, n).sqrt() / 2.0 > 1e-5, "triangle {t:?}");
    }
}

#[test]
fn every_number_is_finite() {
    let numbers = POSITIONS
        .iter()
        .chain(NORMALS.iter())
        .chain(TANGENTS.iter())
        .flatten()
        .chain(MAP_COORDS.iter().flatten())
        .chain(OCCLUSION.iter())
        .chain(ALBEDO_RANGE.iter());
    assert!(numbers.into_iter().all(|v| v.is_finite()));
}

// Largest deviation in the committed file: ||n| - 1| 6.0e-8 (f32 rounding
// of unit vectors); 1e-6 leaves room for that and nothing more.
#[test]
fn normals_are_unit() {
    for n in NORMALS {
        assert!((dot(n, n).sqrt() - 1.0).abs() < 1e-6, "normal {n:?}");
    }
}

/// The tangents run along the panels' rows and are not orthogonal to the
/// normals (|t . n| reaches 0.43); the shader makes the tangent orthogonal
/// itself (`mask_draw::shade`), which fails only for a tangent with no part
/// across its normal. Measured on the committed arrays: the smallest
/// |t - (t . n) n| is 0.903 (vertex 584). The floor, 0.465, about half of
/// that, is a guard beside the measured value against a regenerated
/// table, not a property of the shape.
#[test]
fn no_tangent_is_parallel_to_its_normal() {
    for (n, t) in NORMALS.iter().zip(TANGENTS.iter()) {
        let along = dot(*t, *n);
        let across = sub(*t, n.map(|c| c * along));
        assert!(dot(across, across).sqrt() >= 0.465, "{t:?} on {n:?}");
    }
}

/// Every texel of each map holds the same value: detail R, G = 128 (the
/// normal map's zero as the dental maps write it), B = 255 (no fold
/// occlusion), A = 255; no horizon; an albedo that the draw's decode
/// (`v / 255 * (high - low) + low`, `mask_draw::texel`) turns into exactly
/// 1.0.
#[test]
fn the_maps_are_flat() {
    assert_eq!(MAP_SIZE, [2, 2]);
    assert_eq!(DETAIL, [[128, 128, 255, 255]; 4]);
    assert_eq!(HORIZON, [[0; 4]; 4]);
    assert_eq!(ALBEDO, [85; 4]);
    let [low, high] = ALBEDO_RANGE;
    assert_eq!(f32::from(ALBEDO[0]) / 255.0 * (high - low) + low, 1.0);
}

#[test]
fn occlusion_is_one_everywhere() {
    assert!(OCCLUSION.iter().all(|&o| o == 1.0));
}

#[test]
fn there_are_four_cords_of_48_points() {
    assert_eq!((CORDS.len(), CORDS[0].len()), (4, 48));
    assert!(CORDS.iter().flatten().flatten().all(|v| v.is_finite()));
}

/// Cords 2 and 3 (the -x side) are cords 0 and 1 mirrored in x, exactly:
/// the committed table's largest deviation is 0 (measured; the generator
/// builds each side from mirrored tabs and anchors).
#[test]
fn the_cords_are_mirrored() {
    for (plus, minus) in [(0, 2), (1, 3)] {
        for (p, m) in CORDS[plus].iter().zip(&CORDS[minus]) {
            assert_eq!(*p, [-m[0], m[1], m[2]], "cord {minus}");
        }
    }
}

/// The middle panel's triangles: the generator writes the middle, the
/// upper and the lower panel in that order, each as its +x half then its
/// mirror, with a kept grid of 5 x 16 (middle), 8 x 20 (upper) and 9 x 16
/// (lower) vertices per half: so the middle panel is vertices 0..160 and
/// triangles 0..240 (2 x 4 x 15 x 2). `the_middle_panel_is_the_first_240_triangles`
/// checks it.
const MIDDLE_TRIANGLES: usize = 240;
const MIDDLE_VERTICES: u16 = 160;

#[test]
fn the_middle_panel_is_the_first_240_triangles() {
    let (middle, rest) = TRIANGLES.split_at(MIDDLE_TRIANGLES);
    assert!(middle.iter().flatten().all(|&i| i < MIDDLE_VERTICES));
    assert!(rest.iter().flatten().all(|&i| i >= MIDDLE_VERTICES));
}

/// The point of the triangle `t` nearest to `p` (Ericson, Real-Time
/// Collision Detection, 5.1.5).
fn closest_on_triangle(p: [f32; 3], t: [[f32; 3]; 3]) -> [f32; 3] {
    let [a, b, c] = t;
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let along =
        |o: [f32; 3], d: [f32; 3], k: f32| [o[0] + d[0] * k, o[1] + d[1] * k, o[2] + d[2] * k];
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return along(a, ab, d1 / (d1 - d3));
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return along(a, ac, d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        return along(b, sub(c, b), (d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = 1.0 / (va + vb + vc);
    let (v, w) = (vb * denom, vc * denom);
    along(along(a, ab, v), ac, w)
}

/// The triangle of `range` nearest to `p`, with the distance to it.
fn nearest_triangle(p: [f32; 3], range: std::ops::Range<usize>) -> (usize, f32) {
    range
        .map(|k| {
            let q = closest_on_triangle(p, TRIANGLES[k].map(|i| POSITIONS[usize::from(i)]));
            let d = sub(p, q);
            (k, dot(d, d).sqrt())
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap()
}

/// How far `p` lies behind the middle panel's nearest triangle: positive
/// on the face's side of the cloth (the triangles face away from the head).
fn behind_the_middle_panel(p: [f32; 3]) -> f32 {
    let (k, distance) = nearest_triangle(p, 0..MIDDLE_TRIANGLES);
    let [a, b, c] = TRIANGLES[k].map(|i| POSITIONS[usize::from(i)]);
    let n = cross(sub(b, a), sub(c, a));
    let q = closest_on_triangle(p, [a, b, c]);
    if dot(sub(p, q), n) < 0.0 {
        distance
    } else {
        -distance
    }
}

/// Each cord's first point lies behind the middle panel's cloth by at
/// least 0.2 cm and at most 0.3 cm. Measured: lower cords 0.257 cm, upper
/// cords 0.246 cm (the generator's `TAB_BEHIND`, 0.25, along the panel's
/// normal); both bounds are guards beside those values. The lower one
/// stays above the drawing's 0.12 cm mask margin (`CORD_EPS_MASK`), within
/// which a cord shows as a dot on the panel; the upper one keeps the tab
/// from drifting off the cloth.
#[test]
fn each_cord_starts_behind_the_middle_panel() {
    for (k, cord) in CORDS.iter().enumerate() {
        let behind = behind_the_middle_panel(cord[0]);
        assert!((0.2..=0.3).contains(&behind), "cord {k}: {behind}");
    }
}

/// For the first three points of each cord the nearest triangle of the
/// whole mesh is one of the middle panel's: a welded strip of an outer
/// panel creeping nearer to a tab would fail here.
#[test]
fn no_other_panel_is_nearer_to_a_cords_start() {
    for (k, cord) in CORDS.iter().enumerate() {
        for (n, p) in cord.iter().take(3).enumerate() {
            let (nearest, _) = nearest_triangle(*p, 0..TRIANGLE_COUNT);
            assert!(
                nearest < MIDDLE_TRIANGLES,
                "cord {k}, point {n}: triangle {nearest}"
            );
        }
    }
}

/// Whether the segment from `p` to `q` meets the triangle `t`
/// (Möller-Trumbore, the ray limited to the segment).
fn segment_meets(p: [f32; 3], q: [f32; 3], t: [[f32; 3]; 3]) -> bool {
    let [a, b, c] = t;
    let (e1, e2, d) = (sub(b, a), sub(c, a), sub(q, p));
    let h = cross(d, e2);
    let det = dot(e1, h);
    if det.abs() < 1e-12 {
        return false;
    }
    let s = sub(p, a);
    let u = dot(s, h) / det;
    let qv = cross(s, e1);
    let v = dot(d, qv) / det;
    let t = dot(e2, qv) / det;
    (0.0..=1.0).contains(&u) && v >= 0.0 && u + v <= 1.0 && (0.0..=1.0).contains(&t)
}

/// No segment of any cord crosses a triangle of the mask (4 x 47 x 1,252
/// tests in the canonical frame). A segment lying in a triangle's plane is
/// treated as parallel and not reported; the pixel tests in `mask_draw`
/// see what such a case would draw.
#[test]
fn no_cord_segment_crosses_the_mask() {
    for (k, cord) in CORDS.iter().enumerate() {
        for (n, pair) in cord.windows(2).enumerate() {
            for (m, tri) in TRIANGLES.iter().enumerate() {
                let t = tri.map(|i| POSITIONS[usize::from(i)]);
                assert!(
                    !segment_meets(pair[0], pair[1], t),
                    "cord {k}, segment {n}, triangle {m}"
                );
            }
        }
    }
}

// The dental cords' anchors behind the ears: the last points of the dental
// table (`dental_mask/mesh.rs:16777-16780`, the order +x lower, +x upper,
// -x lower, -x upper), written out because that module is private. A cord's
// last point is its anchor exactly (the generator never moves it and the
// sag is zero there).
const DENTAL_ANCHORS: [[f32; 3]; 4] = [
    [7.804_182, -1.496_868, -4.195_867],
    [8.104_182, 2.673_132, -4.395_867],
    [-7.804_182, -1.496_868, -4.195_867],
    [-8.104_182, 2.673_132, -4.395_867],
];

/// The ear does not move between shapes: each cord ends at the dental
/// cord's anchor within 0.01 cm.
#[test]
fn each_cord_ends_at_the_dental_anchors() {
    for (k, (cord, anchor)) in CORDS.iter().zip(DENTAL_ANCHORS).enumerate() {
        let d = sub(cord[47], anchor);
        assert!(dot(d, d).sqrt() <= 0.01, "cord {k}: {:?}", cord[47]);
    }
}

/// At 0.0 the sampler's footprint starts at texel 0 with weights exactly
/// (1, 0, 0, 0) (`mask_draw::texel`).
#[test]
fn every_map_coordinate_is_zero() {
    assert!(MAP_COORDS.iter().flatten().all(|&c| c.to_bits() == 0));
}

/// The compiled asset passes `MaskMaps::new` (2 x 2 maps), `MaskAsset::new`
/// (every index in range, an empty cord table), `HeadProxy::new` (the
/// dental head proxy) and `MaskShape::new` (inside the trust test's caps).
#[test]
fn the_three_panel_shape_is_built() {
    assert!(MaskShape::three_panel().is_some());
}

// MediaPipe's canonical face, cm: vertex 1 (the nose tip), 61 and 291 (the
// mouth corners) and 151 (mid-forehead), as the dental test names them.
const NOSE_TIP: [f32; 3] = [0.0, -1.126_865, 7.475_604];
const MOUTH_RIGHT: [f32; 3] = [-2.456_206, -4.342_621, 4.283_884];
const MOUTH_LEFT: [f32; 3] = [2.456_206, -4.342_621, 4.283_884];
const FOREHEAD: [f32; 3] = [0.0, 6.545_39, 5.027_311];

/// The real asset through the trust test once: a frontal canonical face
/// 50 cm away in a 1280 x 720 frame. The mask covers the nose tip and both
/// mouth corners, and a forehead point in place of the nose is refused.
#[test]
fn the_three_panel_shape_covers_the_nose_and_mouth_of_a_frontal_face_and_not_the_forehead() {
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let translation = [0.0, 0.0, -50.0];
    let (Some(pose), Some(size), Some(shape)) = (
        FacePose::new(identity, translation, 1.0),
        FrameSize::new(1280, 720).ok(),
        MaskShape::three_panel(),
    ) else {
        panic!("pose, frame or shape refused");
    };
    let at = |p: [f32; 3]| {
        let placed = [
            p[0] + translation[0],
            p[1] + translation[1],
            p[2] + translation[2],
        ];
        project(placed, size).map_or([f32::NAN; 2], |q| [q.x(), q.y()])
    };
    let points = |nose| MaskTestPoints {
        nose_tip: at(nose),
        mouth_right: at(MOUTH_RIGHT),
        mouth_left: at(MOUTH_LEFT),
    };
    assert!(shape.covers(&pose, size, &points(NOSE_TIP)));
    assert!(!shape.covers(&pose, size, &points(FOREHEAD)));
}

// MediaPipe's canonical face (the `.pbtxt` beside the dental maps), cm: the
// lower-eyelid landmarks of `garim-vision/src/gate.rs:272` (the right eye:
// 144, 145, 153) and `:274` (the left eye: 373, 374, 380), which this crate
// cannot depend on.
const LOWER_EYELIDS: [(usize, [f32; 3]); 6] = [
    (144, [-3.670_075, 2.360_153, 3.635_23]),
    (145, [-3.177_186, 2.294_265, 3.775_704]),
    (153, [-2.724_032, 2.315_802, 3.777_151]),
    (373, [3.670_075, 2.360_153, 3.635_23]),
    (374, [3.177_186, 2.294_265, 3.775_704]),
    (380, [2.724_032, 2.315_802, 3.777_151]),
];

/// The canonical face's vertex positions: each `vertex_buffer` entry of
/// the `.pbtxt` in order, five numbers per vertex (x, y, z, u, v).
fn canonical_positions() -> Vec<[f32; 3]> {
    let text = std::str::from_utf8(CANONICAL_PBTXT).unwrap();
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

#[test]
fn the_eyelid_constants_are_the_landmark_files() {
    let canonical = canonical_positions();
    for (id, position) in LOWER_EYELIDS {
        assert_eq!(canonical[id], position, "landmark {id}");
    }
}

/// The difference in canonical y between `landmark` and the highest mesh
/// vertex within 1 cm of it in x: the rule both eye guards below use.
fn gap_below(landmark: [f32; 3]) -> f32 {
    let top = POSITIONS
        .iter()
        .filter(|p| (p[0] - landmark[0]).abs() <= 1.0)
        .map(|p| p[1])
        .fold(f32::NEG_INFINITY, f32::max);
    landmark[1] - top
}

/// For each lower-eyelid landmark, [`gap_below`]. Measured on the committed
/// mesh: 1.085 cm at least (landmarks 153 and 380; 145 and 374: 1.317; 144
/// and 373: 1.448). The bound, three quarters of the smallest, is a guard
/// beside the measured value against a regenerated table, not a property
/// of the shape: how often the mask meets the eyes is measured on clips
/// (ADR-0025).
#[test]
fn the_top_edge_lies_below_the_lower_eyelids_of_the_canonical_face() {
    for (id, eyelid) in LOWER_EYELIDS {
        let gap = gap_below(eyelid);
        assert!(gap >= 0.814, "landmark {id}: {gap}");
    }
}

/// For the inner eye corners (landmarks 133 and 362), [`gap_below`].
/// Measured on the committed mesh: 0.939 cm for both (the mesh is
/// mirrored). The bound, three quarters of that, is the eyelid guard's
/// rule: a guard against a regenerated table. On real faces an inner
/// corner is under the mask on 6.97 % of the face-frames measured (the
/// table of ADR-0025's amendment of 2026-12-18): this canonical gap says
/// nothing about a turned or raised head.
#[test]
fn the_top_edge_lies_below_the_inner_eye_corners_of_the_canonical_face() {
    let canonical = canonical_positions();
    for id in [133, 362] {
        let gap = gap_below(canonical[id]);
        assert!(gap >= 0.704, "landmark {id}: {gap}");
    }
}

/// The highest (`f32::max`) or lowest (`f32::min`) y of the vertices of
/// `positions` within 0.3 cm of the centre line: the mask's top or lower
/// edge at the centre. The band is wider than one vertex column so that a
/// mesh without vertices on x = 0 (the first shape's) is read the same way.
fn at_the_centre(positions: &[[f32; 3]], pick: fn(f32, f32) -> f32, start: f32) -> f32 {
    positions
        .iter()
        .filter(|p| p[0].abs() < 0.3)
        .map(|p| p[1])
        .fold(start, pick)
}

/// The top edge at the centre against the first shape's, both by
/// [`at_the_centre`] on the canonical face. Measured: 2.120 cm against the
/// first shape's 2.337, 0.217 cm below it, asserted within 0.03 cm. This
/// documents the seat the maintainer chose on 2026-12-18 (the generator's
/// `FRONT_Y`, `FRONT_Z` and `UPPER_H`) and guards the next regeneration;
/// the hashes pin the bytes.
#[test]
fn the_centre_top_edge_is_two_millimetres_below_the_first_shapes() {
    let this = at_the_centre(&POSITIONS, f32::max, f32::NEG_INFINITY);
    let first = at_the_centre(&crate::dental_mask::POSITIONS, f32::max, f32::NEG_INFINITY);
    let below = first - this;
    assert!((below - 0.217).abs() <= 0.03, "{this} against {first}");
}

/// The upper panel's centre column in the kept mesh: vertices 160 + 20 r
/// for r = 0..8, all at x = 0, from the crease with the middle panel (r = 0)
/// to the free edge (r = 7). The generator writes the middle, the upper and
/// the lower panel in that order, each as its +x half then its mirror,
/// row by row with 20 columns in the upper panel, column 0 on the centre
/// line (`assets/covers/health-mask/SOURCES.md`, the recorded run).
const UPPER_CENTRE_COLUMN: [usize; 8] = [160, 180, 200, 220, 240, 260, 280, 300];

/// Whether `length` (cm) is within the bound of
/// [`the_upper_panel_centre_column_is_4_21_cm`]: 4.21 within 0.02.
fn within_the_column_bound(length: f32) -> bool {
    (length - 4.21).abs() <= 0.02
}

/// The length of the upper panel's centre column ([`UPPER_CENTRE_COLUMN`])
/// as a polyline: 4.210 cm, asserted as 4.21 within 0.02 cm. The
/// maintainer asked for the mask to sit higher, not to be longer
/// ("늘어나지 않았으면 좋겠는데", 2026-12-17): this guards that. How the
/// pattern's `UPPER_H` is set for it is in the dated row of `UPPER_H` in
/// `assets/covers/health-mask/SOURCES.md`. The bound's power is arithmetic on the bound,
/// asserted below: a column 4.475 cm long, as the seat raised by 0.97 cm
/// with the pattern's upper panel at 5.0 drapes it, fails it. The column
/// leans 57.3 degrees to the view axis, which follows from the seat.
#[test]
fn the_upper_panel_centre_column_is_4_21_cm() {
    let length: f32 = UPPER_CENTRE_COLUMN
        .windows(2)
        .map(|pair| {
            let d = sub(POSITIONS[pair[1]], POSITIONS[pair[0]]);
            dot(d, d).sqrt()
        })
        .sum();
    assert!(
        UPPER_CENTRE_COLUMN.iter().all(|&i| POSITIONS[i][0] == 0.0),
        "the column is not on the centre line"
    );
    assert!(within_the_column_bound(length), "{length}");
    assert!(!within_the_column_bound(4.475));
}

/// The lower edge at the centre, by [`at_the_centre`], against the
/// canonical chin's lowest point (landmark 152, y -9.403): measured 0.527
/// cm above it, asserted within 0.01 cm. The chin's tip shows below the
/// mask by this choice ("응 턱끝이 드러나도 괜찮아", the maintainer,
/// 2026-12-17).
#[test]
fn the_lower_edge_is_half_a_centimetre_above_the_chins_lowest_point() {
    let bottom = at_the_centre(&POSITIONS, f32::min, f32::INFINITY);
    let chin = canonical_positions()[152][1];
    assert!(
        (bottom - chin - 0.527).abs() <= 0.01,
        "{bottom} against {chin}"
    );
}

/// The nose's landmarks of the canonical face: the tip (1, 4), below it
/// (2, 5), the bridge (6, 195, 197) and the wings (98, 327).
const NOSE_LANDMARKS: [usize; 9] = [1, 2, 4, 5, 6, 98, 195, 197, 327];

/// Each nose landmark lies at least 0.218 cm from the mask's nearest
/// triangle (the distance to the closest point on it, unsigned). Measured
/// on the committed mesh: 0.291 cm at the least, at landmark 4. The bound,
/// three quarters of that, is a guard against a regenerated table that
/// pressed the cloth onto the nose, not a property of the shape; a
/// landmark through the cloth is the ray check's to catch
/// (`the_landmarks_that_pass_the_ray_check_are_the_four_recorded_and_none_shows_inside_the_outline`).
#[test]
fn the_nose_landmarks_are_clear_of_the_mask() {
    let canonical = canonical_positions();
    for id in NOSE_LANDMARKS {
        let (_, distance) = nearest_triangle(canonical[id], 0..TRIANGLE_COUNT);
        assert!(distance >= 0.218, "landmark {id}: {distance}");
    }
}

/// The four directions of the ray check, in the order +z, -y, +x, -x.
const DIRECTIONS: [[f32; 3]; 4] = [
    [0.0, 0.0, 1.0],
    [0.0, -1.0, 0.0],
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
];

/// Each triangle's outward normal for `positions`: its face normal by the
/// winding, normalised, turned to agree with the sum of its three
/// vertices' exported normals (`NORMALS`), since the winding alone does not
/// say which side faces away from the head at the folds.
fn outward_normals(positions: &[[f32; 3]]) -> Vec<[f32; 3]> {
    TRIANGLES
        .iter()
        .map(|t| {
            let [a, b, c] = t.map(|i| positions[usize::from(i)]);
            let n = cross(sub(b, a), sub(c, a));
            let n = n.map(|v| v / dot(n, n).sqrt());
            let s = t.map(|i| NORMALS[usize::from(i)]);
            let sum = [0, 1, 2].map(|k| s[0][k] + s[1][k] + s[2][k]);
            if dot(n, sum) < 0.0 { n.map(|v| -v) } else { n }
        })
        .collect()
}

/// The first triangle of `positions` that the ray from `p` along `dir`
/// meets (Möller-Trumbore; no hit where |det| <= 1e-12; a hit where u >= 0,
/// v >= 0, u + v <= 1 and t > 1e-9, edges and corners included): its index
/// and t, the smallest t, the lowest index on a tie.
fn first_triangle_met(p: [f32; 3], dir: [f32; 3], positions: &[[f32; 3]]) -> Option<(usize, f32)> {
    let mut best: Option<(usize, f32)> = None;
    for (k, tri) in TRIANGLES.iter().enumerate() {
        let [a, b, c] = tri.map(|i| positions[usize::from(i)]);
        let (e1, e2) = (sub(b, a), sub(c, a));
        let h = cross(dir, e2);
        let det = dot(e1, h);
        if det.abs() <= 1e-12 {
            continue;
        }
        let s = sub(p, a);
        let u = dot(s, h) / det;
        let q = cross(s, e1);
        let v = dot(dir, q) / det;
        let t = dot(e2, q) / det;
        if u >= 0.0 && v >= 0.0 && u + v <= 1.0 && t > 1e-9 && best.is_none_or(|(_, bt)| t < bt) {
            best = Some((k, t));
        }
    }
    best
}

/// The landmarks of `landmarks` (by index) that come through the mask in
/// some direction d of [`DIRECTIONS`]: the ray from the landmark along -d
/// first meets a triangle on its outer face (outward normal . -d < 0). A
/// landmark whose ray meets nothing is not through. This is the rule of the
/// measurement behind ADR-0025's amendment of 2026-12-18
/// (`~/.garim-scratch/second-mask-raise/NOTE.md`, "The definition
/// implemented"), in f32.
fn through(landmarks: &[[f32; 3]]) -> Vec<usize> {
    let normals = outward_normals(&POSITIONS);
    (0..landmarks.len())
        .filter(|&i| {
            DIRECTIONS.iter().any(|d| {
                let back = d.map(|v| -v);
                first_triangle_met(landmarks[i], back, &POSITIONS)
                    .is_some_and(|(k, _)| dot(normals[k], back) < 0.0)
            })
        })
        .collect()
}

/// Whether the ray from `p` along +z (towards the camera of a frontal
/// face) meets a triangle of the mask: the mask is in front of `p`.
fn covered_along_z(p: [f32; 3]) -> bool {
    first_triangle_met(p, [0.0, 0.0, 1.0], &POSITIONS).is_some()
}

/// Whether `p`'s (x, y) lies outside every triangle of the mask projected
/// along z: `p` is beside the mask's outline seen from the front.
fn outside_the_silhouette(p: [f32; 3]) -> bool {
    TRIANGLES.iter().all(|t| {
        let [a, b, c] = t.map(|i| POSITIONS[usize::from(i)]);
        let side = |u: [f32; 3], v: [f32; 3]| {
            (v[0] - u[0]) * (p[1] - u[1]) - (v[1] - u[1]) * (p[0] - u[0])
        };
        let (s0, s1, s2) = (side(a, b), side(b, c), side(c, a));
        let inside = (s0 >= 0.0 && s1 >= 0.0 && s2 >= 0.0) || (s0 <= 0.0 && s1 <= 0.0 && s2 <= 0.0);
        !inside
    })
}

/// The ray check over the 468 landmarks finds exactly four through the
/// mask: 352 and 123 (beside the cheeks, where the upper panel reaches
/// round) and 171 and 396 (beside the jaw, under the lower panel's side).
/// None of these, nor the lips' middle points (17 and 14 on the lower lip,
/// 0 on the upper) or the chin points (152, 148, 377, 175, 199), shows inside the mask's outline seen from the front:
/// each is either covered along +z or outside the outline (352 and 123
/// covered; 171, 396, 152, 148 and 377 outside; 17, 14, 0, 175 and 199
/// covered). The power of that two-state check, inside the test: a copy of
/// landmark 14 moved 3 cm in +z, in front of the cloth (landmark 14 at z
/// 5.405, the cloth along its +z ray at 6.925), is in neither state.
#[test]
fn the_landmarks_that_pass_the_ray_check_are_the_four_recorded_and_none_shows_inside_the_outline() {
    let landmarks = canonical_positions();
    assert_eq!(through(&landmarks), [123, 171, 352, 396]);
    let states = [
        (352, true),
        (123, true),
        (171, false),
        (396, false),
        (152, false),
        (148, false),
        (377, false),
        (17, true),
        (14, true),
        (0, true),
        (175, true),
        (199, true),
    ];
    for (id, covered) in states {
        let p = landmarks[id];
        let got = (covered_along_z(p), outside_the_silhouette(p));
        assert_eq!(got, (covered, !covered), "landmark {id}");
    }
    let lip = landmarks[14];
    let cloth = first_triangle_met(lip, [0.0, 0.0, 1.0], &POSITIONS).map(|(_, t)| lip[2] + t);
    let in_front = [lip[0], lip[1], lip[2] + 3.0];
    assert!(
        !covered_along_z(in_front) && !outside_the_silhouette(in_front),
        "landmark 14 at z {}, the cloth at {cloth:?}",
        lip[2]
    );
}

/// On the canonical face along +z: the lips' middle points (17 and 14 on
/// the lower lip, 0 on the upper) and the chin's front (175, 199) are
/// behind the mask; the chin's lowest points (152, 148, 377) are not.
/// This is the shape's stated cost, accepted by the maintainer ("응 턱끝이
/// 드러나도 괜찮아", 2026-12-17); how often the lip and the chin show on
/// clips is in ADR-0025's amendment of 2026-12-18.
#[test]
fn the_lower_lip_is_behind_the_mask_and_the_chins_tip_is_not() {
    let landmarks = canonical_positions();
    for id in [17, 14, 0, 175, 199] {
        assert!(covered_along_z(landmarks[id]), "landmark {id}");
    }
    for id in [152, 148, 377] {
        assert!(!covered_along_z(landmarks[id]), "landmark {id}");
    }
}

/// Whether every point of `positions` lies outside the head proxy the
/// renderer hides the mask's back with: its normalised distance from the
/// proxy's centre is at least 1. [`MaskShape::three_panel`] builds its
/// proxy from these two constants.
fn outside_the_head_proxy(positions: &[[f32; 3]]) -> bool {
    let (c, r) = (
        crate::dental_mask::HEAD_PROXY_CENTRE,
        crate::dental_mask::HEAD_PROXY_RADII,
    );
    positions.iter().all(|p| {
        let q = [0, 1, 2].map(|k| (p[k] - c[k]) / r[k]);
        dot(q, q).sqrt() >= 1.0
    })
}

/// No vertex lies inside the head proxy (a vertex inside would be hidden
/// by the proxy where it should be drawn). Measured on the committed mesh:
/// the smallest normalised distance is 1.0027 (the generator pushes a
/// point nearer than 1.0005 out to that distance, `tools/three_panel_maskgen.py`).
/// The predicate's power: a copy with one vertex at the proxy's centre
/// fails it.
#[test]
fn no_vertex_lies_inside_the_head_proxy() {
    assert!(outside_the_head_proxy(&POSITIONS));
    let mut moved = POSITIONS;
    moved[0] = crate::dental_mask::HEAD_PROXY_CENTRE;
    assert!(!outside_the_head_proxy(&moved));
}
