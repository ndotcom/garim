// SPDX-License-Identifier: GPL-3.0-or-later
//! The tray's four glyphs (`assets/tray/`, `docs/ui-spec.md` section 3):
//! every file is the one `SOURCES.md` records, every render is black with
//! alpha at its size, and at 16 px the four drawings keep the parts that
//! tell them apart.

#![expect(
    clippy::unwrap_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

const GLYPHS: [&str; 4] = ["camera", "mask-dot", "mask-solid", "mask-hollow"];

/// Windows' small-icon sizes at 100, 125, 150 and 200 %, Linux's 32 and
/// macOS's 22-point menu bar at 2x.
const SIZES: [u32; 5] = [16, 20, 24, 32, 44];

/// Pixels `(x, y)` of the 16 px renders in the middle of the mask's body:
/// filled in the solid and the dot mask, open in the hollow one.
const BODY_MIDDLE: [(u32, u32); 4] = [(7, 7), (8, 7), (7, 8), (8, 8)];

/// Pixels of the 16 px renders inside the two ear loops, open in every
/// mask.
const LOOP_HOLES: [(u32, u32); 4] = [(2, 7), (2, 8), (13, 7), (13, 8)];

/// Pixels of the 16 px renders where the loops' arms meet the body,
/// opaque in every mask. The fourth join, (12, 10), lies in the dot
/// mask's clear ring round its badge, so it is checked for the solid
/// and the hollow mask only.
const ARM_JOINS: [(u32, u32); 3] = [(3, 5), (3, 10), (12, 5)];
const ARM_JOIN_BESIDE_THE_BADGE: (u32, u32) = (12, 10);

/// The pixel of the 16 px renders at the badge's centre in the bottom
/// right of `mask-dot`.
const BADGE: (u32, u32) = (13, 12);

/// A pixel of the 32 px renders in the clear ring between the badge and
/// the body: body in the solid mask, open in the dot mask.
const RING: (u32, u32) = (22, 21);

/// The badge's centre and the ring's outer radius plus one pixel, in
/// pixels of the 32 px renders (in units: (13.5, 12.5), radius 3.4).
const BADGE_CENTRE_32: (f32, f32) = (27.0, 25.0);
const BEYOND_THE_RING_32: f32 = 7.8;

/// Pixels of the 32 px renders beside the body's tips, above the nose and
/// below the chin, open in every mask: a body with a flat top and bottom,
/// or a square one, would fill them.
const BESIDE_THE_TIPS_32: [(u32, u32); 4] = [(10, 6), (21, 6), (10, 25), (21, 25)];

/// Pixels of the 32 px renders at the body's tips, the nose's and the
/// chin's centre, filled in every mask.
const AT_THE_TIPS_32: [(u32, u32); 4] = [(15, 6), (16, 6), (15, 25), (16, 25)];

/// Pixels of the 32 px renders on row 16: just inside the body's left and
/// right sides (filled in every mask), and two units further in (open in
/// the hollow mask, filled in the others).
const HOLLOW_OUTLINE_32: [(u32, u32); 2] = [(7, 16), (24, 16)];
const HOLLOW_INSIDE_32: [(u32, u32); 2] = [(10, 16), (21, 16)];

/// Pixels of the 32 px renders two units from the badge's centre, above
/// it and left of it: inside its 2.4-unit radius.
const BADGE_EDGE_32: [(u32, u32); 2] = [(27, 21), (23, 25)];

/// The box of the hollow mask's inset at 16 px (`[4, 12)` on both axes);
/// at 32 px it doubles. Outside it the solid and the hollow mask are one
/// drawing.
const INSET_BOX_16: std::ops::Range<u32> = 4..12;

/// Pixels of the 16 px camera, in its body's square corners and its
/// left edge beside the loops, that no mask fills.
const CAMERA_ONLY: [(u32, u32); 8] = [
    (0, 3),
    (1, 3),
    (0, 4),
    (0, 11),
    (1, 11),
    (2, 7),
    (2, 8),
    (15, 4),
];

const MASKS: [&str; 3] = ["mask-dot", "mask-solid", "mask-hollow"];

fn tray_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/tray")
}

/// The width, height and RGBA bytes of `name`.
fn decoded(name: &str) -> (u32, u32, Vec<u8>) {
    let bytes = std::fs::read(tray_dir().join(name)).unwrap();
    let icon = eframe::icon_data::from_png_bytes(&bytes).unwrap();
    (icon.width, icon.height, icon.rgba)
}

/// The alpha of pixel `(x, y)` of `glyph`'s render at `size`.
fn alpha_at(glyph: &str, size: u32) -> impl Fn((u32, u32)) -> u8 {
    let (width, _, rgba) = decoded(&format!("{glyph}-{size}.png"));
    move |(x, y)| rgba[4 * (y * width + x) as usize + 3]
}

/// The alpha of pixel `(x, y)` of `glyph`'s 16 px render.
fn alpha_16(glyph: &str) -> impl Fn((u32, u32)) -> u8 {
    alpha_at(glyph, 16)
}

/// The `(path, SHA-256)` rows of a `SOURCES.md`: table rows whose first
/// cell is a path in backticks and whose last backticked value is 64 hex
/// digits (the form `cover_artwork.rs` reads).
fn recorded_hashes(sources: &str) -> Vec<(String, String)> {
    sources
        .lines()
        .filter_map(|line| {
            let mut quoted = line.strip_prefix("| `")?.split('`').step_by(2);
            let path = quoted.next()?;
            let hash = quoted.last()?;
            let is_hash = hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit());
            is_hash.then(|| (path.to_owned(), hash.to_ascii_lowercase()))
        })
        .collect()
}

/// What is wrong in `dir` against `rows`: a recorded file that is missing
/// or whose SHA-256 differs, and a file other than `SOURCES.md` with no
/// row.
fn hash_mismatches(dir: &Path, rows: &[(String, String)]) -> Vec<String> {
    let mut wrong = Vec::new();
    for (path, hash) in rows {
        match std::fs::read(dir.join(path)) {
            Ok(bytes) => {
                let actual: String = Sha256::digest(&bytes)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                if actual != *hash {
                    wrong.push(format!("{path}: hash differs"));
                }
            }
            Err(_) => wrong.push(format!("{path}: missing")),
        }
    }
    for entry in std::fs::read_dir(dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        if name != "SOURCES.md" && !rows.iter().any(|(recorded, _)| *recorded == name) {
            wrong.push(format!("{name}: no row"));
        }
    }
    wrong
}

fn recorded_rows() -> Vec<(String, String)> {
    recorded_hashes(&std::fs::read_to_string(tray_dir().join("SOURCES.md")).unwrap())
}

#[test]
fn every_recorded_file_matches_its_hash() {
    let rows = recorded_rows();
    // Each glyph's SVG and its renders, and the folder's `.gitattributes`.
    assert_eq!(rows.len(), GLYPHS.len() * (SIZES.len() + 1) + 1, "{rows:?}");
    assert_eq!(hash_mismatches(&tray_dir(), &rows), Vec::<String>::new());
}

#[test]
fn a_changed_byte_a_missing_file_or_a_missing_row_is_caught() {
    let copy = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("tray-hash-check");
    let _ = std::fs::remove_dir_all(&copy);
    std::fs::create_dir_all(&copy).unwrap();
    for entry in std::fs::read_dir(tray_dir()).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), copy.join(entry.file_name())).unwrap();
    }
    let rows: Vec<(String, String)> = recorded_rows()
        .into_iter()
        .filter(|(path, _)| path != "mask-solid-44.png")
        .collect();
    let changed = copy.join("camera-16.png");
    let mut bytes = std::fs::read(&changed).unwrap();
    bytes[100] ^= 1;
    std::fs::write(&changed, bytes).unwrap();
    std::fs::remove_file(copy.join("mask-dot.svg")).unwrap();
    let mut wrong = hash_mismatches(&copy, &rows);
    wrong.sort();
    assert_eq!(
        wrong,
        [
            "camera-16.png: hash differs",
            "mask-dot.svg: missing",
            "mask-solid-44.png: no row",
        ]
    );
}

#[test]
fn every_render_has_its_size_and_only_black_with_alpha() {
    for glyph in GLYPHS {
        for size in SIZES {
            let name = format!("{glyph}-{size}.png");
            let bytes = std::fs::read(tray_dir().join(&name)).unwrap();
            // IHDR follows the 8-byte signature and the chunk's length and
            // type: width, height, then bit depth at 24 and colour type at
            // 25 (6 is RGBA).
            assert_eq!((bytes[24], bytes[25]), (8, 6), "{name}");
            let (width, height, rgba) = decoded(&name);
            assert_eq!((width, height), (size, size), "{name}");
            let (pixels, rest) = rgba.as_chunks::<4>();
            assert!(rest.is_empty(), "{name}");
            assert!(pixels.iter().all(|pixel| pixel[..3] == [0, 0, 0]), "{name}");
        }
    }
}

#[test]
fn the_hollow_mask_is_open_where_the_solid_mask_is_filled() {
    let (hollow, solid, dot) = (
        alpha_16("mask-hollow"),
        alpha_16("mask-solid"),
        alpha_16("mask-dot"),
    );
    for at in BODY_MIDDLE {
        assert_eq!((hollow(at), solid(at), dot(at)), (0, 255, 255), "{at:?}");
    }
}

#[test]
fn the_loops_are_open_and_joined_to_the_body_in_every_mask() {
    for mask in MASKS {
        let alpha = alpha_16(mask);
        for at in LOOP_HOLES {
            assert_eq!(alpha(at), 0, "{mask} {at:?}");
        }
        for at in ARM_JOINS {
            assert_eq!(alpha(at), 255, "{mask} {at:?}");
        }
    }
    for mask in ["mask-solid", "mask-hollow"] {
        assert_eq!(alpha_16(mask)(ARM_JOIN_BESIDE_THE_BADGE), 255, "{mask}");
    }
}

/// Outside the hollow mask's inset the solid and the hollow mask are the
/// same pixels, the loops included; the dot mask's share of that outline
/// is `the_dot_mask_is_the_solid_mask_outside_the_badges_ring`.
#[test]
fn the_three_masks_share_one_outline() {
    for (size, scale) in [(16, 1), (32, 2)] {
        let (hollow, solid) = (alpha_at("mask-hollow", size), alpha_at("mask-solid", size));
        let inset = INSET_BOX_16.start * scale..INSET_BOX_16.end * scale;
        for y in 0..size {
            for x in 0..size {
                if !(inset.contains(&x) && inset.contains(&y)) {
                    assert_eq!(hollow((x, y)), solid((x, y)), "{size} px {:?}", (x, y));
                }
            }
        }
    }
}

/// The two files draw the same loop and body arcs split at different
/// points (the dot's are cut by the ring), and the renderer flattens each
/// curve only to within a tenth of a device pixel (cairo's tolerance), so
/// an edge pixel may differ by a few alpha levels; 16 is well below a
/// visible change and well above the 7 measured.
#[test]
fn the_dot_mask_is_the_solid_mask_outside_the_badges_ring() {
    let (dot, solid) = (alpha_at("mask-dot", 32), alpha_at("mask-solid", 32));
    let (cx, cy) = BADGE_CENTRE_32;
    for y in 0..32 {
        for x in 0..32 {
            let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
            if dx.hypot(dy) > BEYOND_THE_RING_32 {
                let (d, s) = (dot((x, y)), solid((x, y)));
                assert!(d.abs_diff(s) <= 16, "{:?}: dot {d}, solid {s}", (x, y));
            }
        }
    }
}

#[test]
fn only_the_dot_glyph_has_the_badge() {
    let dot = alpha_16("mask-dot");
    let (solid, hollow) = (alpha_16("mask-solid"), alpha_16("mask-hollow"));
    assert_eq!((dot(BADGE), solid(BADGE), hollow(BADGE)), (255, 0, 0));
    let (dot, solid) = (alpha_at("mask-dot", 32), alpha_at("mask-solid", 32));
    assert_eq!((dot(RING), solid(RING)), (0, 255));
}

#[test]
fn the_body_comes_to_a_point_at_nose_and_chin() {
    for mask in MASKS {
        let alpha = alpha_at(mask, 32);
        for at in BESIDE_THE_TIPS_32 {
            assert_eq!(alpha(at), 0, "{mask} {at:?}");
        }
        for at in AT_THE_TIPS_32 {
            assert_eq!(alpha(at), 255, "{mask} {at:?}");
        }
    }
}

#[test]
fn the_hollow_outline_is_thin() {
    let (hollow, solid) = (alpha_at("mask-hollow", 32), alpha_at("mask-solid", 32));
    for at in HOLLOW_OUTLINE_32 {
        assert_eq!((hollow(at), solid(at)), (255, 255), "{at:?}");
    }
    for at in HOLLOW_INSIDE_32 {
        assert_eq!((hollow(at), solid(at)), (0, 255), "{at:?}");
    }
}

#[test]
fn the_badge_has_its_size() {
    let dot = alpha_at("mask-dot", 32);
    for at in BADGE_EDGE_32 {
        assert_eq!(dot(at), 255, "{at:?}");
    }
}

#[test]
fn the_camera_fills_what_no_mask_fills() {
    let camera = alpha_16("camera");
    let masks = MASKS.map(alpha_16);
    for at in CAMERA_ONLY {
        assert_eq!(camera(at), 255, "{at:?}");
        for (mask, alpha) in MASKS.iter().zip(&masks) {
            assert_eq!(alpha(at), 0, "{mask} {at:?}");
        }
    }
}

#[test]
fn the_sources_have_no_text_no_raster_and_no_outside_reference() {
    const FORBIDDEN: [&str; 15] = [
        "<!",
        "<script",
        "<foreignObject",
        "<text",
        "<image",
        "href",
        "url(",
        "<style",
        "Gradient",
        "<pattern",
        "<filter",
        "<metadata",
        "inkscape",
        "sodipodi",
        "stroke",
    ];
    for glyph in GLYPHS {
        let svg = std::fs::read_to_string(tray_dir().join(format!("{glyph}.svg"))).unwrap();
        for word in FORBIDDEN {
            assert!(!svg.contains(word), "{glyph}.svg has {word}");
        }
        assert!(svg.contains(r#"viewBox="0 0 16 16""#), "{glyph}.svg");
        let fills: Vec<&str> = svg
            .split(r#" fill=""#)
            .skip(1)
            .map(|rest| rest.split('"').next().unwrap())
            .collect();
        assert!(!fills.is_empty(), "{glyph}.svg");
        assert!(
            fills.iter().all(|fill| *fill == "#000"),
            "{glyph}.svg: {fills:?}"
        );
    }
}
