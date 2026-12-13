// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the dental mask's compiled asset: its hashes, sizes, ranges and
//! the orientation of its maps. The generator is not run here (Python is not
//! on every runner); the hashes tie the asset to the generator's text, and
//! `assets/covers/health-mask/SOURCES.md` records the manual two-run check.

use super::maps::{ALBEDO, DETAIL, DETAIL_BYTES, HORIZON, HORIZON_BYTES, MAP_COORDS};
use super::mesh::{
    ALBEDO_RANGE, CORDS, MAP_SIZE, NORMALS, OCCLUSION, TANGENTS, TRIANGLE_COUNT, UVS, VERTEX_COUNT,
};
use super::{HEAD_PROXY_CENTRE, HEAD_PROXY_RADII, POSITIONS, TRIANGLES};
use crate::{MaskShape, MaskTestPoints};
use garim_core::{FacePose, FrameSize, project};
use sha2::{Digest, Sha256};

// The only copy of the asset's hashes; SOURCES.md points here. Text files
// are hashed with LF line ends (a Windows checkout may turn them to CRLF);
// the raw maps and the canonical face are hashed as bytes (`.gitattributes`
// keeps `assets/covers/**` unconverted).
const MESH_RS_SHA256: &str = "84ed958f12ea28c4ed9088ff0accca7820bce393ca677116e59f90b266e2a194";
const MASKGEN_PY_SHA256: &str = "04fd3cf1aa1c705a53726e97bdeecf7ec3c576e5e83105bca38c8e0ae4b2a60e";
const DETAIL_SHA256: &str = "5a74dc7d2e907dbe480de65af4404a61e2c639902836d908cd54bfb21f22290e";
const HORIZON_SHA256: &str = "ea023196352f6a937794fc9b4ddf9e513481e684d27e74ebbbbfe067e1001d20";
const ALBEDO_SHA256: &str = "b9ac4c74223156e31e47fd030a79628892d91d79315b43cfae1d71a2a2a2e0f2";
const CANONICAL_PBTXT_SHA256: &str =
    "55ca7c4c7bf195673b9d12a1b5d49d4b9c82b5ade8fed4b565496590866e359d";

const MESH_RS: &str = include_str!("mesh.rs");
const MASKGEN_PY: &str = include_str!("../../tools/maskgen.py");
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

/// Index of the texel a map coordinate (0..1) lies in.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "coordinates are checked to lie in 0..=1 by map_coordinates_lie_on_the_maps"
)]
fn texel_index(uv: f32, size: usize) -> usize {
    ((uv * size as f32).floor() as usize).min(size - 1)
}

fn median(mut values: Vec<u8>) -> u8 {
    values.sort_unstable();
    values[values.len() / 2]
}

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
fn the_committed_asset_has_the_pinned_hashes() {
    let got = [
        ("mesh.rs", sha256_hex(with_lf(MESH_RS).as_bytes())),
        ("maskgen.py", sha256_hex(with_lf(MASKGEN_PY).as_bytes())),
        ("dental_detail.rgba", sha256_hex(DETAIL_BYTES)),
        ("dental_horizon.rgba", sha256_hex(HORIZON_BYTES)),
        ("dental_albedo.gray", sha256_hex(ALBEDO)),
        ("canonical pbtxt", sha256_hex(CANONICAL_PBTXT)),
    ];
    let want = [
        ("mesh.rs", MESH_RS_SHA256),
        ("maskgen.py", MASKGEN_PY_SHA256),
        ("dental_detail.rgba", DETAIL_SHA256),
        ("dental_horizon.rgba", HORIZON_SHA256),
        ("dental_albedo.gray", ALBEDO_SHA256),
        ("canonical pbtxt", CANONICAL_PBTXT_SHA256),
    ];
    assert_eq!(got, want.map(|(n, h)| (n, h.to_owned())));
}

#[test]
fn the_mesh_has_475_vertices_and_864_triangles() {
    assert_eq!((VERTEX_COUNT, TRIANGLE_COUNT), (475, 864));
}

// The SHA-256 of the frozen file of the resampling the maintainer chose
// (`V4.bin`, kept outside the repository with the search that made it;
// SOURCES.md, "The resampling"), recorded before the mesh was regenerated.
// The full computed grid is not in the repository, so this hash is the one
// proof that the committed mesh is that subset, vertex for vertex and
// triangle for triangle.
const FROZEN_RESAMPLING_SHA256: &str =
    "96ad2ba4ed19659b70c14e6bc8dfec83c500f8ea543f1c4bef2e58bb85b77541";

#[test]
fn the_mesh_is_the_frozen_resampling() {
    // The frozen file's layout, little-endian, no padding: u32 vertex
    // count, u32 triangle count, then positions, normals, tangents, map
    // coordinates and occlusion as f32, then the triangles as u16.
    let mut bytes = Vec::new();
    for count in [VERTEX_COUNT, TRIANGLE_COUNT] {
        bytes.extend(u32::try_from(count).unwrap().to_le_bytes());
    }
    let floats = POSITIONS
        .iter()
        .chain(&NORMALS)
        .chain(&TANGENTS)
        .flatten()
        .chain(UVS.iter().flatten())
        .chain(&OCCLUSION);
    bytes.extend(floats.flat_map(|x| x.to_le_bytes()));
    bytes.extend(TRIANGLES.iter().flatten().flat_map(|i| i.to_le_bytes()));
    assert_eq!(bytes.len(), 27_992);
    assert_eq!(sha256_hex(&bytes), FROZEN_RESAMPLING_SHA256);
}

#[test]
fn the_maps_are_512_by_388_with_no_remainder() {
    let texels = 512 * 388;
    assert_eq!(MAP_SIZE, [512, 388]);
    assert_eq!(
        [DETAIL_BYTES.len(), HORIZON_BYTES.len(), ALBEDO.len()],
        [texels * 4, texels * 4, texels]
    );
    assert_eq!([DETAIL.len(), HORIZON.len()], [texels, texels]);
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

#[test]
fn map_coordinates_lie_on_the_maps() {
    assert!(UVS.iter().flatten().all(|uv| (0.0..=1.0).contains(uv)));
    let [w, h] = MAP_SIZE.map(|s| s as f32);
    assert!(
        MAP_COORDS
            .iter()
            .all(|&[x, y]| { (-0.5..=w - 0.5).contains(&x) && (-0.5..=h - 0.5).contains(&y) })
    );
}

// Largest deviations in the committed file: |n| - 1 6.0e-8, |t| - 1 6.0e-8,
// n . t 8.9e-8 (f32 rounding of unit vectors); 1e-6 leaves room for that
// and nothing more.
#[test]
fn normals_and_tangents_are_unit_and_orthogonal() {
    const TOLERANCE: f32 = 1e-6;
    for (n, t) in NORMALS.iter().zip(TANGENTS.iter()) {
        assert!((dot(*n, *n).sqrt() - 1.0).abs() < TOLERANCE, "normal {n:?}");
        assert!(
            (dot(*t, *t).sqrt() - 1.0).abs() < TOLERANCE,
            "tangent {t:?}"
        );
        assert!(dot(*n, *t).abs() < TOLERANCE, "{n:?} . {t:?}");
    }
}

// The smallest triangle of the committed mesh is 3.6e-3 cm^2; 1e-5 cm^2
// (a square of 0.03 mm) would be a sliver no rasteriser could draw.
#[test]
fn no_triangle_is_degenerate_in_the_canonical_frame() {
    for t in TRIANGLES {
        let [a, b, c] = t.map(|i| POSITIONS[usize::from(i)]);
        let n = cross(sub(b, a), sub(c, a));
        assert!(dot(n, n).sqrt() / 2.0 > 1e-5, "triangle {t:?}");
    }
}

#[test]
fn occlusion_lies_in_zero_to_one() {
    assert!(OCCLUSION.iter().all(|o| (0.0..=1.0).contains(o)));
}

#[test]
fn every_number_is_finite() {
    let numbers = POSITIONS
        .iter()
        .chain(NORMALS.iter())
        .chain(TANGENTS.iter())
        .chain(CORDS.iter().flatten())
        .flatten()
        .chain(UVS.iter().flatten())
        .chain(OCCLUSION.iter())
        .chain(ALBEDO_RANGE.iter())
        .chain(HEAD_PROXY_CENTRE.iter())
        .chain(HEAD_PROXY_RADII.iter());
    assert!(numbers.into_iter().all(|v| v.is_finite()));
}

/// Pins the maps' row order (row 0 = the sheet's top) and the binding
/// channel: on the centre column, the top edge's vertex lies in the top
/// rows inside the sewn band, and the hem's vertex in the bottom rows. Both
/// ends are sewn, so the map's own orientation is pinned by the bands'
/// depths: the top band is about 30 texels deep on this column, the hem's
/// about 10, so 20 texels in from each edge only the top is still sewn (a
/// map stored upside down fails here).
///
/// Which flips are caught where: a map stored upside down, here; a mesh
/// whose texture coordinates are mirrored either way,
/// `texture_coordinates_follow_the_mesh_left_to_right_and_top_to_bottom`;
/// the normal map's R and G swapped, `the_folds_show_in_the_normal_maps_green`.
/// A map stored mirrored left to right is caught only by the hash pin: the
/// mask is nearly symmetric, and no feature of the maps tells its sides
/// apart robustly.
#[test]
fn the_top_edge_vertex_samples_the_binding_band() {
    let centre: Vec<usize> = (0..VERTEX_COUNT)
        .filter(|&i| (UVS[i][0] - 0.5).abs() < 1e-6)
        .collect();
    let by_height = |a: &&usize, b: &&usize| POSITIONS[**a][1].total_cmp(&POSITIONS[**b][1]);
    let (Some(&top), Some(&hem)) = (
        centre.iter().max_by(by_height),
        centre.iter().min_by(by_height),
    ) else {
        panic!("no vertex on the centre column");
    };
    let row = |i: usize| texel_index(UVS[i][1], MAP_SIZE[1]);
    let column = texel_index(UVS[top][0], MAP_SIZE[0]);
    assert!(row(top) <= 2, "top edge at row {}", row(top));
    let binding = |row: usize| DETAIL[row * MAP_SIZE[0] + column][3];
    assert_eq!(binding(row(top)), 255);
    assert!(row(hem) >= 385, "hem at row {}", row(hem));
    assert_eq!(binding(row(top) + 20), 255, "20 texels below the top edge");
    assert!(binding(row(hem) - 20) < 255, "20 texels above the hem");
}

/// In the sewn bands, where the fabric lies flat, the normal map's x and y
/// have medians near the written zero, 128 (R 127 and G 129 in the
/// committed map). Catches a map written on another scale or offset (a
/// signed or 0..1-to-0..127 encoding moves the medians far off); does not
/// pin that the zero is written exactly 128, nor the decode (in `maps`).
#[test]
fn flat_fabric_reads_near_zero_in_the_sewn_bands() {
    let band = || DETAIL.iter().filter(|t| t[3] == 255);
    let red = median(band().map(|t| t[0]).collect());
    let green = median(band().map(|t| t[1]).collect());
    assert!((126..=130).contains(&red), "R median {red}");
    assert!((126..=130).contains(&green), "G median {green}");
}

/// The generated constants against the ellipsoid the measurement used,
/// as ADR-0025, section 1, names it, which the generator writes as
/// `PROXY_C`/`PROXY_R`; the hash test pins the generator's text, so a
/// generator that wrote other values fails one of the two.
#[test]
fn the_head_proxy_is_the_one_the_measurement_used() {
    assert_eq!(HEAD_PROXY_CENTRE, [0.0, -0.75, -2.5]);
    assert_eq!(HEAD_PROXY_RADII, [7.15, 11.5, 6.9]);
}

/// The compiled asset passes `MaskMesh::new` (every index in range),
/// `HeadProxy::new` (finite, positive radii) and `MaskShape::new` (inside
/// the trust test's caps of 4,096 vertices and 8,192 triangles).
#[test]
fn the_dental_shape_is_built() {
    assert!(MaskShape::dental().is_some());
}

// The caps, written out again so a change of either side is seen here at
// build time; `MaskShape::new` checks them too.
const _: () = assert!(VERTEX_COUNT <= 4096 && TRIANGLE_COUNT <= 8192);

// MediaPipe's canonical face (the `.pbtxt` beside the maps), cm: vertex 1
// (the nose tip), 61 and 291 (the mouth corners) and 151 (mid-forehead).
const NOSE_TIP: [f32; 3] = [0.0, -1.126_865, 7.475_604];
const MOUTH_RIGHT: [f32; 3] = [-2.456_206, -4.342_621, 4.283_884];
const MOUTH_LEFT: [f32; 3] = [2.456_206, -4.342_621, 4.283_884];
const FOREHEAD: [f32; 3] = [0.0, 6.545_39, 5.027_311];

/// The real asset through the trust test once: a frontal canonical face
/// 50 cm away in a 1280 x 720 frame (about 150 px between the eyes). The
/// mask covers the nose tip and both mouth corners, and a forehead point
/// in place of the nose is refused.
#[test]
fn the_dental_shape_covers_the_nose_and_mouth_of_a_frontal_face_and_not_the_forehead() {
    let identity = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let translation = [0.0, 0.0, -50.0];
    let (Some(pose), Some(size), Some(shape)) = (
        FacePose::new(identity, translation, 1.0),
        FrameSize::new(1280, 720).ok(),
        MaskShape::dental(),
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

/// Texture coordinates run with the mesh: u grows to the mask's right (+x)
/// and v grows downward (row 0 at the top). Every vertex left of x = -1 cm
/// has u < 0.5 and right of x = 1 cm u > 0.5; every vertex above y = 0 has
/// v < 0.5 and below y = -4 cm v > 0.5 (the turn under the chin keeps the
/// lowest centimetres from being monotone, so the test uses bands).
#[test]
fn texture_coordinates_follow_the_mesh_left_to_right_and_top_to_bottom() {
    for (p, uv) in POSITIONS.iter().zip(UVS.iter()) {
        if p[0] < -1.0 {
            assert!(uv[0] < 0.5, "{p:?} at {uv:?}");
        }
        if p[0] > 1.0 {
            assert!(uv[0] > 0.5, "{p:?} at {uv:?}");
        }
        if p[1] > 0.0 {
            assert!(uv[1] < 0.5, "{p:?} at {uv:?}");
        }
        if p[1] < -4.0 {
            assert!(uv[1] > 0.5, "{p:?} at {uv:?}");
        }
    }
}

/// The pleats are steps up and down the column, so the normal map's y (G)
/// varies far more than its x (R) away from the sewn bands (mean distance
/// from 128: G about 21, R about 5 in the committed map). Catches R and G
/// swapped.
#[test]
fn the_folds_show_in_the_normal_maps_green() {
    let spread = |channel: usize| {
        let (sum, count) = DETAIL
            .iter()
            .filter(|t| t[3] == 0)
            .fold((0_u64, 0_u64), |(sum, count), t| {
                (sum + u64::from(t[channel].abs_diff(128)), count + 1)
            });
        sum / count.max(1)
    };
    assert!(
        spread(1) > 2 * spread(0),
        "G {} against R {}",
        spread(1),
        spread(0)
    );
}
