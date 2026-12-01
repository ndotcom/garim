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

/// Pixels `(x, y)` of the 16 px renders below the eyes and above the
/// mouth: the middle of the face, filled in the solid mask and open in
/// the hollow one.
const FACE_MIDDLE: [(u32, u32); 8] = [
    (6, 9),
    (7, 9),
    (8, 9),
    (9, 9),
    (6, 10),
    (7, 10),
    (8, 10),
    (9, 10),
];

/// Pixels of the 16 px renders on the masks' shared outline, where it is
/// fully opaque: the span of the forehead's first whole row (row 2; row 1
/// is the anti-aliased curve of the crown), and the left and right
/// columns just inside the anti-aliased edge (3 and 12) over the middle
/// rows, beside the eyes.
const OUTLINE: [(u32, u32); 12] = [
    (6, 2),
    (7, 2),
    (8, 2),
    (9, 2),
    (3, 5),
    (3, 6),
    (3, 7),
    (3, 8),
    (12, 5),
    (12, 6),
    (12, 7),
    (12, 8),
];

/// Pixels of the 16 px renders at the centre of the dot in the bottom
/// right corner of `mask-dot`, outside the masks' shared outline.
const DOT: [(u32, u32); 5] = [(14, 13), (13, 14), (14, 14), (15, 14), (14, 15)];

/// The 3x3 corner block of the 16 px renders that holds the dot: columns
/// and rows 13 to 15.
const DOT_CORNER: std::ops::RangeInclusive<u32> = 13..=15;

/// Pixels of the 16 px camera in its lens, the trapezoid right of the
/// body, which lies right of every mask's outline.
const LENS: [(u32, u32); 10] = [
    (14, 5),
    (15, 5),
    (14, 6),
    (15, 6),
    (14, 7),
    (15, 7),
    (14, 8),
    (15, 8),
    (14, 9),
    (15, 9),
];

/// Pixels of the 16 px camera at its body's square left corners, top and
/// bottom, where every mask's rounded outline leaves the tile empty.
const BODY_CORNERS: [(u32, u32); 6] = [(0, 3), (1, 3), (0, 4), (0, 10), (0, 11), (1, 11)];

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

/// The alpha of pixel `(x, y)` of `glyph`'s 16 px render.
fn alpha_16(glyph: &str) -> impl Fn((u32, u32)) -> u8 {
    let (width, _, rgba) = decoded(&format!("{glyph}-16.png"));
    move |(x, y)| rgba[4 * (y * width + x) as usize + 3]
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
    let (hollow, solid) = (alpha_16("mask-hollow"), alpha_16("mask-solid"));
    for at in FACE_MIDDLE {
        assert_eq!((hollow(at), solid(at)), (0, 255), "{at:?}");
    }
    // An outline, not an empty picture.
    for at in OUTLINE {
        assert_eq!(hollow(at), 255, "{at:?}");
    }
}

#[test]
fn the_three_masks_share_one_outline() {
    let (hollow, solid) = (alpha_16("mask-hollow"), alpha_16("mask-solid"));
    for at in OUTLINE {
        assert_eq!((hollow(at), solid(at)), (255, 255), "{at:?}");
    }
}

/// With `the_three_masks_share_one_outline`, the dot glyph has the masks'
/// outline too.
#[test]
fn the_dot_mask_is_the_solid_mask_plus_the_dot() {
    let (dot, solid) = (alpha_16("mask-dot"), alpha_16("mask-solid"));
    for y in 0..16 {
        for x in 0..16 {
            if !(DOT_CORNER.contains(&x) && DOT_CORNER.contains(&y)) {
                assert_eq!(dot((x, y)), solid((x, y)), "{:?}", (x, y));
            }
        }
    }
}

#[test]
fn only_the_dot_glyph_has_the_dot() {
    let dot = alpha_16("mask-dot");
    let (solid, hollow) = (alpha_16("mask-solid"), alpha_16("mask-hollow"));
    for at in DOT {
        assert_eq!((dot(at), solid(at), hollow(at)), (255, 0, 0), "{at:?}");
    }
}

#[test]
fn the_camera_has_a_lens_and_square_corners_no_mask_has() {
    let camera = alpha_16("camera");
    let masks = MASKS.map(alpha_16);
    for at in LENS.into_iter().chain(BODY_CORNERS) {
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
