// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the three-panel mask's compiled asset: its hashes, counts and
//! ranges. The generator is not run here (Python is not on every runner);
//! the hashes tie the table to the generator's text, and
//! `assets/covers/health-mask/SOURCES.md` records the manual runs.

use super::maps::{ALBEDO, ALBEDO_RANGE, DETAIL, HORIZON, MAP_SIZE};
use super::mesh::{NORMALS, POSITIONS, TANGENTS, TRIANGLE_COUNT, TRIANGLES, VERTEX_COUNT};
use super::{CORDS, MAP_COORDS, OCCLUSION};
use crate::{MaskShape, MaskTestPoints};
use garim_core::{FacePose, FrameSize, project};
use sha2::{Digest, Sha256};

// The only copy of the asset's hashes; SOURCES.md points here. Text files
// are hashed with LF line ends (a Windows checkout may turn them to CRLF);
// the canonical face is hashed as bytes (`.gitattributes` keeps
// `assets/covers/**` unconverted).
const MESH_RS_SHA256: &str = "2ba9c4785b6e7bea35b589dc1c4baaaf9100087c896ab420321d174d3572f777";
const GENERATOR_PY_SHA256: &str =
    "093a358ee5e054063d563c4c90186a74663bff70f8208dc8d0c2e86ad82307f7";
const CANONICAL_PBTXT_SHA256: &str =
    "55ca7c4c7bf195673b9d12a1b5d49d4b9c82b5ade8fed4b565496590866e359d";

// The frozen mesh's four arrays, each as the generator's binary output
// holds it (little-endian, without the 8-byte header of counts).
const POSITIONS_SHA256: &str = "11d72527aad3443a5b26e28fa9d36a60b548c12b510909cf5cfff150070fd515";
const NORMALS_SHA256: &str = "3905a15e5a361c02ac4f530af2048b0547eb777732badfecd5f29e48c5fd70be";
const TANGENTS_SHA256: &str = "a0eefb83fde3b29f740740880c3c97ebb5ec8d35af48b269aa0c94402dd809de";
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

// The smallest triangle of the committed mesh is 1.9e-5 cm^2 (a sliver at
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
/// normals (|t . n| reaches 0.37); the shader makes the tangent orthogonal
/// itself (`mask_draw::shade`), which fails only for a tangent with no part
/// across its normal. Measured on the committed arrays: the smallest
/// |t - (t . n) n| is 0.930 (vertex 300). The floor, half of that, is a
/// guard beside the measured value against a regenerated table, not a
/// property of the shape.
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
fn the_cords_are_empty() {
    assert!(CORDS.is_empty());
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

/// For each lower-eyelid landmark, the difference in canonical y between
/// it and the highest mesh vertex within 1 cm of it in x. Measured on the
/// committed mesh with this rule: 1.858 cm at least (landmarks 153 and
/// 380; 144 and 373: 2.318; 145 and 374: 2.109). The bound, three quarters
/// of the smallest, is a guard beside the measured value against a
/// regenerated table, not a property of the shape.
#[test]
fn the_top_edge_lies_below_the_lower_eyelids_of_the_canonical_face() {
    for (id, eyelid) in LOWER_EYELIDS {
        let top = POSITIONS
            .iter()
            .filter(|p| (p[0] - eyelid[0]).abs() <= 1.0)
            .map(|p| p[1])
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(
            eyelid[1] - top >= 1.393,
            "landmark {id}: {}",
            eyelid[1] - top
        );
    }
}
