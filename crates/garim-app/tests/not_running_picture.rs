// SPDX-License-Identifier: GPL-3.0-or-later
//! The picture the camera drivers show while Garim is not running
//! (`assets/not-running/`, see its `SOURCES.md`): every file is the one
//! the record names; the PNG has only the chunks and header a driver
//! accepts; every pixel is opaque; outside the icon's and the glyph's
//! rectangles every pixel is the neutral grey a driver relies on; inside
//! them the pixels are the committed icon and the committed glyph render
//! blended over that grey; and the record says what the picture is made
//! of, with the icon's own record copied whole.

#![expect(
    clippy::unwrap_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// A rectangle of the picture, in pixels from its top-left corner.
#[derive(Clone, Copy, Debug)]
struct Rect {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

const WIDTH: usize = 1280;
const HEIGHT: usize = 720;

/// Where `assets/icon/garim-256.png` is drawn, at its own 256 pixels.
const ICON: Rect = Rect {
    x: 512,
    y: 143,
    w: 256,
    h: 256,
};

/// Where `video-off-96.png`'s alpha is drawn in [`INK`].
const GLYPH: Rect = Rect {
    x: 592,
    y: 481,
    w: 96,
    h: 96,
};

/// The drivers' neutral grey, the same on every channel.
const GREY: u8 = 0x80;

/// The glyph's colour, the same on every channel.
const INK: u8 = 0x17;

const SVG_ADDRESS: &str =
    "https://raw.githubusercontent.com/lucide-icons/lucide/1.91.0/icons/video-off.svg";

const RENDER_COMMAND: &str = "rsvg-convert -w 96 -h 96 assets/not-running/video-off.svg -o assets/not-running/video-off-96.png";

const COMPOSE_COMMAND: &str =
    "python3 assets/not-running/compose.py assets/not-running/not-running.png";

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/not-running")
}

fn icon_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon")
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(dir().join(name)).unwrap()
}

fn record() -> String {
    std::fs::read_to_string(dir().join("SOURCES.md")).unwrap()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Every run of whitespace, line ends included, as one space, so a phrase
/// broken across lines (LF or CRLF) is found.
fn joined(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The `(path, SHA-256)` rows of a `SOURCES.md`: table rows whose first
/// cell is a path in backticks and whose last backticked value is 64 hex
/// digits (the form `icon_artwork.rs` reads).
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
                if sha256_hex(&bytes) != *hash {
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

/// A PNG's chunks after its 8-byte signature, as (type, data); each chunk
/// is its length, type, data and CRC.
fn chunks(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    let mut at = 8;
    while at < bytes.len() {
        let length = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
        let kind = String::from_utf8_lossy(&bytes[at + 4..at + 8]).into_owned();
        found.push((kind, bytes[at + 8..at + 8 + length].to_vec()));
        at += 12 + length;
    }
    found
}

/// The width, height and stored RGBA bytes of a PNG.
fn rgba(bytes: &[u8]) -> (u32, u32, Vec<u8>) {
    let image = eframe::icon_data::from_png_bytes(bytes).unwrap();
    (image.width, image.height, image.rgba)
}

/// `src` over the grey by `alpha`, on stored 8-bit values, rounded to the
/// nearest (255 is odd, so no exact half arises).
fn blend(src: u8, alpha: u8) -> u8 {
    let (src, alpha) = (u32::from(src), u32::from(alpha));
    ((src * alpha + u32::from(GREY) * (255 - alpha) + 127) / 255) as u8
}

fn inside(rect: Rect, x: usize, y: usize) -> bool {
    (rect.x..rect.x + rect.w).contains(&x) && (rect.y..rect.y + rect.h).contains(&y)
}

/// The picture's RGBA bytes, checked to be 1280 x 720.
fn picture() -> Vec<u8> {
    let (width, height, pixels) = rgba(&read("not-running.png"));
    assert_eq!((width, height), (WIDTH as u32, HEIGHT as u32));
    pixels
}

fn pixel(pixels: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
    let at = 4 * (y * width + x);
    pixels[at..at + 4].try_into().unwrap()
}

#[test]
fn every_file_is_the_one_recorded() {
    let rows = recorded_hashes(&record());
    // The SVG, its render, the script, the picture and `.gitattributes`.
    assert_eq!(rows.len(), 5, "{rows:?}");
    assert_eq!(hash_mismatches(&dir(), &rows), Vec::<String>::new());
}

#[test]
fn the_icon_drawn_is_the_committed_render() {
    let text = record();
    let (_, after) = text.split_once("## Inputs").expect("no ## Inputs section");
    let line = after
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .expect("nothing under ## Inputs");
    assert!(line.starts_with('`'), "{line}");
    let quoted: Vec<&str> = line.split('`').skip(1).step_by(2).collect();
    assert_eq!(quoted.first(), Some(&"assets/icon/garim-256.png"), "{line}");
    let hash = *quoted.last().unwrap();
    let actual = sha256_hex(&std::fs::read(icon_dir().join("garim-256.png")).unwrap());
    assert_eq!(hash, actual, "the Inputs line and the file");
    let icon_rows =
        recorded_hashes(&std::fs::read_to_string(icon_dir().join("SOURCES.md")).unwrap());
    let icon_row = icon_rows
        .iter()
        .find(|(path, _)| path == "garim-256.png")
        .expect("no garim-256.png row in assets/icon/SOURCES.md");
    assert_eq!(hash, icon_row.1, "the Inputs line and the icon's record");
}

#[test]
fn the_header_is_what_a_driver_accepts() {
    let bytes = read("not-running.png");
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let found = chunks(&bytes);
    let kinds: Vec<&str> = found.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(kinds, ["IHDR", "IDAT", "IEND"]);
    // Width 1280, height 720, depth 8, colour type 6 (RGBA), compression,
    // filter and interlace 0.
    assert_eq!(
        found[0].1,
        [0, 0, 0x05, 0x00, 0, 0, 0x02, 0xD0, 8, 6, 0, 0, 0]
    );
}

#[test]
fn every_pixel_is_opaque() {
    let pixels = picture();
    let clear = pixels.as_chunks::<4>().0.iter().position(|p| p[3] != 0xFF);
    assert_eq!(clear.map(|i| (i % WIDTH, i / WIDTH)), None);
}

#[test]
fn outside_the_two_rectangles_every_pixel_is_the_neutral_grey() {
    let pixels = picture();
    let wrong = (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .filter(|&(x, y)| !inside(ICON, x, y) && !inside(GLYPH, x, y))
        .find(|&(x, y)| pixel(&pixels, WIDTH, x, y) != [GREY, GREY, GREY, 0xFF]);
    if let Some((x, y)) = wrong {
        panic!(
            "({x}, {y}) is {:?}, not the grey",
            pixel(&pixels, WIDTH, x, y)
        );
    }
}

#[test]
fn the_icon_rectangle_is_the_icon_over_grey() {
    let pixels = picture();
    let icon_png = std::fs::read(icon_dir().join("garim-256.png")).unwrap();
    let (width, height, icon) = rgba(&icon_png);
    assert_eq!((width as usize, height as usize), (ICON.w, ICON.h));
    let mut differs = false;
    for y in 0..ICON.h {
        for x in 0..ICON.w {
            let [r, g, b, a] = pixel(&icon, ICON.w, x, y);
            let expected = [blend(r, a), blend(g, a), blend(b, a), 0xFF];
            let actual = pixel(&pixels, WIDTH, ICON.x + x, ICON.y + y);
            assert_eq!(actual, expected, "icon pixel ({x}, {y})");
            differs |= actual != [GREY, GREY, GREY, 0xFF];
        }
    }
    assert!(differs, "the icon's rectangle is blank");
}

#[test]
fn the_glyph_rectangle_is_the_render_in_one_colour_over_grey() {
    let pixels = picture();
    let (width, height, glyph) = rgba(&read("video-off-96.png"));
    assert_eq!((width as usize, height as usize), (GLYPH.w, GLYPH.h));
    let (mut solid, mut clear) = (false, false);
    for y in 0..GLYPH.h {
        for x in 0..GLYPH.w {
            let a = pixel(&glyph, GLYPH.w, x, y)[3];
            solid |= a == 255;
            clear |= a == 0;
            let ink = blend(INK, a);
            let actual = pixel(&pixels, WIDTH, GLYPH.x + x, GLYPH.y + y);
            assert_eq!(actual, [ink, ink, ink, 0xFF], "glyph pixel ({x}, {y})");
        }
    }
    assert!(solid && clear, "the render is blank or a solid square");
}

#[test]
fn the_rectangles_are_centred() {
    assert_eq!(ICON.x * 2 + ICON.w, WIDTH);
    assert_eq!(GLYPH.x * 2 + GLYPH.w, WIDTH);
    assert_eq!(ICON.y, HEIGHT - (GLYPH.y + GLYPH.h));
    let apart = ICON.y + ICON.h <= GLYPH.y
        || GLYPH.y + GLYPH.h <= ICON.y
        || ICON.x + ICON.w <= GLYPH.x
        || GLYPH.x + GLYPH.w <= ICON.x;
    assert!(apart, "{ICON:?} and {GLYPH:?} overlap");
}

#[test]
fn the_glyph_file_is_a_lucide_source_file_and_the_record_says_where_from() {
    let svg = String::from_utf8(read("video-off.svg")).unwrap();
    for attribute in [
        r#"viewBox="0 0 24 24""#,
        r#"stroke="currentColor""#,
        r#"stroke-width="2""#,
    ] {
        assert!(svg.contains(attribute), "the SVG lacks {attribute}");
    }
    assert!(joined(&record()).contains(SVG_ADDRESS));
}

/// The icon's record, from the line after its title up to `## Derived
/// files`, as it must stand inside this record.
fn icon_record() -> String {
    let text = std::fs::read_to_string(icon_dir().join("SOURCES.md")).unwrap();
    let (_, after) = text.split_once("# Sources of the app icon").unwrap();
    let (origin, _) = after.split_once("## Derived files").unwrap();
    joined(origin)
}

/// What the record's text lacks or claims wrongly.
fn record_faults(text: &str) -> Vec<String> {
    const REQUIRED: [&str; 15] = [
        "OpenAI",
        "generated image",
        "not a hand-drawn one",
        "We hereby assign to you all our right, title, and interest, if any, in and to Output.",
        "https://openai.com/policies/terms-of-use/",
        "effective 2026-01-01",
        "We do not claim any ownership rights to your Content.",
        "https://www.adobe.com/legal/terms.html",
        "to the extent that the file is subject to copyright",
        "ISC",
        "assets/icons/LICENSE",
        "1.91.0",
        RENDER_COMMAND,
        COMPOSE_COMMAND,
        "No optimiser",
    ];
    const FORBIDDEN: [&str; 7] = [
        "own drawing",
        "drawn by",
        "hand-made",
        "no third-party origin",
        "nothing traced",
        "made for Garim",
        "©",
    ];
    let normal = joined(text);
    let mut faults = Vec::new();
    for phrase in REQUIRED {
        if !normal.contains(phrase) {
            faults.push(format!("lacks {phrase:?}"));
        }
    }
    for phrase in FORBIDDEN {
        if normal.contains(phrase) {
            faults.push(format!("says {phrase:?}"));
        }
    }
    if text
        .lines()
        .any(|line| line.trim().starts_with("Copyright"))
    {
        faults.push("a line starts with Copyright".to_owned());
    }
    if !normal.contains(&icon_record()) {
        faults.push("lacks the icon's record, whole".to_owned());
    }
    faults
}

#[test]
fn the_record_says_what_the_picture_is_made_of() {
    let text = record();
    assert_eq!(record_faults(&text), Vec::<String>::new());
    let crlf = text.replace('\n', "\r\n");
    assert_eq!(record_faults(&crlf), Vec::<String>::new());
}

#[test]
fn the_record_states_the_rectangles_and_colours_the_tests_check() {
    let normal = joined(&record());
    for phrase in [
        format!("{WIDTH} x {HEIGHT} pixels"),
        format!("x {}, y {}, {} x {}", ICON.x, ICON.y, ICON.w, ICON.h),
        format!("x {}, y {}, {} x {}", GLYPH.x, GLYPH.y, GLYPH.w, GLYPH.h),
        format!("0x{GREY:02X}, 0x{GREY:02X}, 0x{GREY:02X}, 0xFF"),
        format!("#{INK:02x}{INK:02x}{INK:02x}"),
    ] {
        assert!(normal.contains(&phrase), "the record lacks {phrase:?}");
    }
}

#[test]
fn blend_rounds_to_nearest_over_grey() {
    assert_eq!(blend(0, 0), 0x80);
    assert_eq!(blend(0x17, 255), 0x17);
    assert_eq!(blend(255, 128), 192);
    assert_eq!(blend(0, 128), 64);
}

#[test]
fn chunks_lists_each_chunk_in_order() {
    let chunk = |kind: &[u8], data: &[u8]| -> Vec<u8> {
        let mut out = (data.len() as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(data);
        out.extend_from_slice(&[0; 4]);
        out
    };
    let mut file = b"\x89PNG\r\n\x1a\n".to_vec();
    file.extend(chunk(b"IHDR", &[1; 13]));
    file.extend(chunk(b"sRGB", &[0]));
    file.extend(chunk(b"IEND", &[]));
    assert_eq!(
        chunks(&file),
        [
            ("IHDR".to_owned(), vec![1; 13]),
            ("sRGB".to_owned(), vec![0]),
            ("IEND".to_owned(), vec![]),
        ]
    );
}

#[test]
fn recorded_hashes_skips_a_row_without_a_hash() {
    let hash = "ab".repeat(32);
    let table = format!(
        "| File | SHA-256 |\n| --- | --- |\n| `a.png` | `{hash}` |\n| `b.png` | `short` |\n"
    );
    assert_eq!(recorded_hashes(&table), [("a.png".to_owned(), hash)]);
}

#[test]
fn record_faults_names_each_fault() {
    let text = record();
    let crlf_claim = format!("{text}\r\nThe glyph is our own\r\ndrawing.\r\n");
    assert_eq!(record_faults(&crlf_claim), ["says \"own drawing\""]);
    let copyright = format!("{text}\n  Copyright 2026 someone\n");
    assert_eq!(record_faults(&copyright), ["a line starts with Copyright"]);
    let (head, tail) = text.split_once("it is not recorded; ").unwrap();
    let shortened = format!("{head}{tail}");
    assert_eq!(
        record_faults(&shortened),
        ["lacks the icon's record, whole"]
    );
}

#[test]
fn hash_mismatches_names_a_changed_a_missing_and_an_unrecorded_file() {
    // A fixed name of its own: the crate's test binaries share this
    // directory, and each checkout has its own target directory.
    let copy = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("not-running-hash-check");
    let _ = std::fs::remove_dir_all(&copy);
    std::fs::create_dir_all(&copy).unwrap();
    for entry in std::fs::read_dir(dir()).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), copy.join(entry.file_name())).unwrap();
    }
    let rows = recorded_hashes(&record());
    let changed = copy.join("not-running.png");
    let mut bytes = std::fs::read(&changed).unwrap();
    bytes[100] ^= 1;
    std::fs::write(&changed, bytes).unwrap();
    std::fs::remove_file(copy.join("compose.py")).unwrap();
    std::fs::write(copy.join("stray.txt"), b"x").unwrap();
    let mut wrong = hash_mismatches(&copy, &rows);
    std::fs::remove_dir_all(&copy).unwrap();
    wrong.sort();
    assert_eq!(
        wrong,
        [
            "compose.py: missing",
            "not-running.png: hash differs",
            "stray.txt: no row",
        ]
    );
}
