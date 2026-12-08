// SPDX-License-Identifier: GPL-3.0-or-later
//! The app icon (`assets/icon/`, see its `SOURCES.md`): every file is the
//! one `SOURCES.md` records; every render is the tile at its size, the
//! master averaged down; the `.ico` holds the renders' own pixels; the
//! `.icns` holds every size Apple names with the tile inside its margin;
//! and `SOURCES.md` states where the picture came from.

#![expect(
    clippy::unwrap_used,
    reason = "harness helpers outside #[test] functions; a failed setup fails the test"
)]

use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

/// The sizes of `garim-<n>.png` besides the master, which are also the
/// `.ico`'s entries in their order.
const SIZES: [usize; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

const MASTER: usize = 1024;

/// The renders of `SIZES` that divide the master: each pixel is one whole
/// block of it.
const DIVIDING: [usize; 4] = [16, 32, 64, 256];

/// The `.icns` chunk types `iconutil` writes, with the side of each
/// picture. `ic04` and `ic05` are `ARGB` run-length chunks, the rest PNG.
const ICNS_PICTURES: [(&str, usize); 10] = [
    ("ic04", 16),
    ("ic05", 32),
    ("ic07", 128),
    ("ic08", 256),
    ("ic09", 512),
    ("ic10", 1024),
    ("ic11", 32),
    ("ic12", 64),
    ("ic13", 256),
    ("ic14", 512),
];

/// The bound of 8-bit rounding on a picture's mean alpha.
const SHARE_TOLERANCE: f64 = 0.002;

fn icon_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/icon")
}

fn read(name: &str) -> Vec<u8> {
    std::fs::read(icon_dir().join(name)).unwrap()
}

/// The side and RGBA bytes of a square PNG.
fn decoded_png(bytes: &[u8]) -> (usize, Vec<u8>) {
    let icon = eframe::icon_data::from_png_bytes(bytes).unwrap();
    assert_eq!(icon.width, icon.height);
    (icon.width as usize, icon.rgba)
}

/// The RGBA bytes of `garim-<side>.png`.
fn render(side: usize) -> Vec<u8> {
    let (decoded_side, rgba) = decoded_png(&read(&format!("garim-{side}.png")));
    assert_eq!(decoded_side, side);
    rgba
}

fn alpha_plane(rgba: &[u8]) -> Vec<u8> {
    rgba.iter().skip(3).step_by(4).copied().collect()
}

/// The mean alpha of a plane, from 0 (clear) to 1 (opaque).
fn mean_alpha(alpha: &[u8]) -> f64 {
    let sum: u64 = alpha.iter().map(|&a| u64::from(a)).sum();
    sum as f64 / (alpha.len() as f64 * 255.0)
}

fn master_mean() -> f64 {
    mean_alpha(&alpha_plane(&render(MASTER)))
}

fn be_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn le_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn le_u16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

/// The width and height in a PNG's IHDR, which follows the 8-byte
/// signature and the chunk's length and type.
fn png_size(png: &[u8]) -> (u32, u32) {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(&png[12..16], b"IHDR");
    (be_u32(png, 16), be_u32(png, 20))
}

#[test]
fn every_render_has_the_size_in_its_name() {
    for side in SIZES.into_iter().chain([MASTER]) {
        let name = format!("garim-{side}.png");
        let bytes = read(&name);
        assert_eq!(png_size(&bytes), (side as u32, side as u32), "{name}");
        // Bit depth 8, colour type 6 (RGBA).
        assert_eq!((bytes[24], bytes[25]), (8, 6), "{name}");
        assert_eq!(render(side).len(), side * side * 4, "{name}");
    }
}

#[test]
fn the_icon_tile_is_opaque_inside_and_clear_at_its_corners() {
    for side in SIZES.into_iter().chain([MASTER]) {
        let alpha = alpha_plane(&render(side));
        let at = |x: usize, y: usize| alpha[y * side + x];
        let last = side - 1;
        for corner in [(0, 0), (last, 0), (0, last), (last, last)] {
            assert_eq!(at(corner.0, corner.1), 0, "{side} {corner:?}");
        }
        let (half, quarter) = (side / 2, side / 4);
        let inside = [
            (half, half),
            (quarter, half),
            (3 * side / 4, half),
            (half, quarter),
            (half, 3 * side / 4),
        ];
        for (x, y) in inside {
            assert_eq!(at(x, y), 255, "{side} {:?}", (x, y));
        }
    }
}

#[test]
fn the_master_is_transparent_outside_and_opaque_inside() {
    let alpha = alpha_plane(&render(MASTER));
    let at = |x: usize, y: usize| alpha[y * MASTER + x];
    let last = MASTER - 1;
    for corner in [(0, 0), (last, 0), (0, last), (last, last)] {
        assert_eq!(at(corner.0, corner.1), 0, "{corner:?}");
    }
    let half = MASTER / 2;
    for along in 8..MASTER - 8 {
        assert_eq!(at(along, half), 255, "row at {along}");
        assert_eq!(at(half, along), 255, "column at {along}");
    }
}

/// How far `alpha`'s mean alpha is from `master_mean`, when farther than
/// 8-bit rounding allows.
fn share_fault(alpha: &[u8], master_mean: f64) -> Option<f64> {
    let difference = (mean_alpha(alpha) - master_mean).abs();
    (difference > SHARE_TOLERANCE).then_some(difference)
}

#[test]
fn the_tile_keeps_its_share_at_every_size() {
    let master = master_mean();
    for side in SIZES {
        let fault = share_fault(&alpha_plane(&render(side)), master);
        assert_eq!(fault, None, "{side}: master {master}");
    }
}

/// The mean of each premultiplied colour channel (red, green, blue) of an
/// RGBA picture: the sum of colour x alpha over n pixels, divided by
/// n x 255 x 255, from 0 to 1.
fn premultiplied_means(rgba: &[u8]) -> [f64; 3] {
    let mut sums = [0_u64; 3];
    for pixel in rgba.as_chunks::<4>().0 {
        for (sum, &colour) in sums.iter_mut().zip(pixel) {
            *sum += u64::from(colour) * u64::from(pixel[3]);
        }
    }
    let scale = (rgba.len() / 4) as f64 * 255.0 * 255.0;
    sums.map(|sum| sum as f64 / scale)
}

/// The channels (0 red, 1 green, 2 blue) of `rgba` whose premultiplied
/// mean is farther from `expected` than [`SHARE_TOLERANCE`], with the
/// difference. Each pixel's stored colour and alpha are each rounded by at
/// most half a level, so its colour x alpha / 255² is off by at most about
/// 1/255 (0.0039), and the master's too; but these rounding errors are
/// unbiased and average out over a picture's pixels: on the committed
/// files the largest difference is 0.00018 (`garim-16.png`, red), so the
/// alpha share's 0.002 is kept, about ten times that, and still below the
/// one-pixel bound; swapping the master's red and blue moves those two
/// means by about 0.64.
fn colour_share_fault(rgba: &[u8], expected: [f64; 3]) -> Vec<(usize, f64)> {
    premultiplied_means(rgba)
        .into_iter()
        .zip(expected)
        .map(|(mean, wanted)| (mean - wanted).abs())
        .enumerate()
        .filter(|&(_, difference)| difference > SHARE_TOLERANCE)
        .collect()
}

#[test]
fn the_renders_keep_the_masters_colour_at_every_size() {
    let master = premultiplied_means(&render(MASTER));
    for side in SIZES {
        let fault = colour_share_fault(&render(side), master);
        assert_eq!(fault, [], "{side}: master {master:?}");
    }
}

#[test]
fn the_icns_pictures_keep_the_masters_colour() {
    let share = (824.0 / 1024.0_f64).powi(2);
    let expected = premultiplied_means(&render(MASTER)).map(|mean| mean * share);
    let icns = read("Garim.icns");
    let chunks = icns_chunks(&icns);
    // The two `ARGB` chunks are left out: their colour planes are
    // straight, not premultiplied, and are not compared.
    for (kind, _) in ICNS_PICTURES {
        let (_, data) = chunks.iter().find(|(found, _)| found == kind).unwrap();
        if data.starts_with(b"ARGB") {
            continue;
        }
        let fault = colour_share_fault(&decoded_png(data).1, expected);
        assert_eq!(fault, [], "{kind}: expected {expected:?}");
    }
}

#[test]
fn the_colour_share_check_catches_swapped_red_and_blue() {
    let master = render(MASTER);
    let means = premultiplied_means(&master);
    assert_eq!(colour_share_fault(&master, means), []);
    let mut swapped = master.clone();
    for pixel in swapped.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let channels: Vec<usize> = colour_share_fault(&swapped, means)
        .into_iter()
        .map(|(channel, _)| channel)
        .collect();
    assert_eq!(channels, [0, 2]);
}

#[test]
fn the_share_check_catches_a_render_that_is_too_opaque() {
    // A 2x2 master with one opaque pixel of four, and a render of it that
    // took that pixel alone, as nearest-neighbour would.
    let master = mean_alpha(&[255, 0, 0, 0]);
    assert_eq!(share_fault(&[255], master), Some(0.75));
    assert_eq!(share_fault(&[64], master), None);
}

/// The pixels of `render` (side `side`, RGBA) that are not the area mean
/// of their block of `master` (side `master_side`): alpha within 1 of the
/// block's mean alpha and, where alpha >= 8, each premultiplied colour
/// channel within 3 of the block's premultiplied mean.
fn averaging_faults(master: &[u8], master_side: usize, render: &[u8], side: usize) -> Vec<String> {
    let block = master_side / side;
    let count = (block * block) as f64;
    let mut faults = Vec::new();
    for (index, pixel) in render.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (index % side, index / side);
        // Premultiplied red, green and blue (colour x alpha), then alpha.
        let mut sums = [0_u64; 4];
        for row in y * block..(y + 1) * block {
            for column in x * block..(x + 1) * block {
                let source = &master[4 * (row * master_side + column)..][..4];
                let alpha = u64::from(source[3]);
                for channel in 0..3 {
                    sums[channel] += u64::from(source[channel]) * alpha;
                }
                sums[3] += alpha;
            }
        }
        let alpha = sums[3] as f64 / count;
        if (f64::from(pixel[3]) - alpha).abs() > 1.0 {
            faults.push(format!("({x}, {y}): alpha {} for {alpha}", pixel[3]));
            continue;
        }
        if pixel[3] < 8 {
            continue;
        }
        for channel in 0..3 {
            let mean = sums[channel] as f64 / count / 255.0;
            let mine = f64::from(pixel[channel]) * f64::from(pixel[3]) / 255.0;
            if (mine - mean).abs() > 3.0 {
                faults.push(format!("({x}, {y}): channel {channel} {mine} for {mean}"));
            }
        }
    }
    faults
}

#[test]
fn the_small_renders_are_the_master_averaged() {
    let master = render(MASTER);
    for side in DIVIDING {
        let faults = averaging_faults(&master, MASTER, &render(side), side);
        let first = &faults[..faults.len().min(5)];
        assert!(
            faults.is_empty(),
            "{side}: {} faults, {first:?}",
            faults.len()
        );
    }
}

#[test]
fn the_averaging_check_catches_nearest_neighbour_and_swapped_channels() {
    // A 4x4 master whose 2x2 blocks each have one opaque red pixel at the
    // top left, the rest clear.
    let mut master = vec![0_u8; 4 * 4 * 4];
    for (x, y) in [(0, 0), (2, 0), (0, 2), (2, 2)] {
        master[4 * (y * 4 + x)..][..4].copy_from_slice(&[255, 0, 0, 255]);
    }
    let averaged = [255, 0, 0, 64].repeat(4);
    assert_eq!(
        averaging_faults(&master, 4, &averaged, 2),
        Vec::<String>::new()
    );
    let nearest = [255, 0, 0, 255].repeat(4);
    assert_eq!(averaging_faults(&master, 4, &nearest, 2).len(), 4);
    // An opaque master, and a render with red and blue swapped.
    let opaque = [200, 10, 10, 255].repeat(16);
    let swapped = [10, 10, 200, 255].repeat(4);
    assert_eq!(averaging_faults(&opaque, 4, &swapped, 2).len(), 8);
}

/// The `.ico`'s entries: the side its directory gives (0 means 256), and
/// the entry's bytes.
fn ico_entries(ico: &[u8]) -> Vec<(usize, &[u8])> {
    // ICONDIR: reserved 0, type 1 (icon), the count.
    assert_eq!((le_u16(ico, 0), le_u16(ico, 2)), (0, 1));
    (0..usize::from(le_u16(ico, 4)))
        .map(|index| {
            let entry = &ico[6 + 16 * index..][..16];
            let side = |byte: u8| if byte == 0 { 256 } else { usize::from(byte) };
            assert_eq!(side(entry[0]), side(entry[1]), "entry {index}");
            let (length, offset) = (le_u32(entry, 8) as usize, le_u32(entry, 12) as usize);
            (side(entry[0]), ico.get(offset..offset + length).unwrap())
        })
        .collect()
}

/// The bytes of one row of the AND mask of a DIB of `side`: one bit per
/// pixel, the row padded to 32 bits.
fn mask_row(side: usize) -> usize {
    side.div_ceil(32) * 4
}

#[test]
fn the_ico_holds_exactly_the_eight_entries() {
    let ico = read("garim.ico");
    let entries = ico_entries(&ico);
    let sides: Vec<usize> = entries.iter().map(|(side, _)| *side).collect();
    assert_eq!(sides, SIZES);
    // Each ICONDIRENTRY, the 256 one's too: no palette (colour count 0),
    // reserved 0, one plane, 32 bits per pixel.
    for index in 0..SIZES.len() {
        let entry = &ico[6 + 16 * index..][..16];
        let fields = (entry[2], entry[3], le_u16(entry, 4), le_u16(entry, 6));
        assert_eq!(fields, (0, 0, 1, 32), "entry {index}");
    }
    for (side, bytes) in entries {
        if side == 256 {
            assert_eq!(png_size(bytes), (256, 256));
            continue;
        }
        // BITMAPINFOHEADER: its size, the side, twice the side (colour and
        // mask), one plane, 32 bits, no compression, the image's size.
        let image = 4 * side * side + side * mask_row(side);
        let header = (
            le_u32(bytes, 0),
            le_u32(bytes, 4) as usize,
            le_u32(bytes, 8) as usize,
            le_u16(bytes, 12),
            le_u16(bytes, 14),
            le_u32(bytes, 16),
            le_u32(bytes, 20) as usize,
        );
        assert_eq!(header, (40, side, 2 * side, 1, 32, 0, image), "{side}");
        assert_eq!(bytes.len(), 40 + image, "{side}");
    }
}

/// Where a DIB entry of `side` differs from `rgba`: its pixels are BGRA,
/// bottom row first, after the 40-byte header; then the AND mask, bottom
/// row first, a bit set (most significant first) where alpha is 0.
fn dib_faults(dib: &[u8], side: usize, rgba: &[u8]) -> Vec<String> {
    let mask = 40 + 4 * side * side;
    let mut faults = Vec::new();
    for stored_row in 0..side {
        let y = side - 1 - stored_row;
        for x in 0..side {
            let stored = &dib[40 + 4 * (stored_row * side + x)..][..4];
            let wanted = &rgba[4 * (y * side + x)..][..4];
            if stored != [wanted[2], wanted[1], wanted[0], wanted[3]] {
                faults.push(format!("({x}, {y}): {stored:?} for {wanted:?}"));
            }
            let byte = dib[mask + stored_row * mask_row(side) + x / 8];
            let set = byte & (0x80 >> (x % 8)) != 0;
            if set != (wanted[3] == 0) {
                faults.push(format!("({x}, {y}): mask bit {set}"));
            }
        }
    }
    faults
}

#[test]
fn every_ico_bitmap_equals_its_png() {
    let ico = read("garim.ico");
    for (side, bytes) in ico_entries(&ico) {
        if side == 256 {
            assert!(bytes == read("garim-256.png"), "the 256 entry");
            continue;
        }
        let faults = dib_faults(bytes, side, &render(side));
        let first = &faults[..faults.len().min(5)];
        assert!(
            faults.is_empty(),
            "{side}: {} faults, {first:?}",
            faults.len()
        );
    }
    // One pixel of the 64 px entry with the byte order written out: (12, 1)
    // of the orange tile, where red and blue differ by more than 60, is
    // stored in row 64 - 1 - 1 from the bottom, blue first.
    let (_, dib) = ico_entries(&ico)[6];
    let png = render(64);
    let (x, y) = (12, 1);
    let stored = 40 + 4 * ((64 - 1 - y) * 64 + x);
    let wanted = 4 * (y * 64 + x);
    assert!(png[wanted].abs_diff(png[wanted + 2]) > 60);
    assert_eq!(dib[stored], png[wanted + 2], "blue at offset 0");
    assert_eq!(dib[stored + 2], png[wanted], "red at offset 2");
}

#[test]
fn the_bitmap_check_catches_swapped_red_and_blue_and_a_wrong_mask() {
    let ico = read("garim.ico");
    let (side, dib) = ico_entries(&ico)[6];
    let png = render(side);
    assert_eq!(dib_faults(dib, side, &png), Vec::<String>::new());
    let mut swapped = png.clone();
    for pixel in swapped.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    assert!(!dib_faults(dib, side, &swapped).is_empty());
    let mut wrong_mask = dib.to_vec();
    // The corner (0, 0) is clear, so its bit, in the mask's top row (stored
    // last), is set; clear it.
    let top_row = 40 + 4 * side * side + (side - 1) * mask_row(side);
    wrong_mask[top_row] &= 0x7f;
    assert_eq!(dib_faults(&wrong_mask, side, &png).len(), 1);
}

/// The `.icns`'s chunks: each type and its data after the 8-byte header.
fn icns_chunks(icns: &[u8]) -> Vec<(String, &[u8])> {
    assert_eq!(&icns[..4], b"icns");
    assert_eq!(be_u32(icns, 4) as usize, icns.len());
    let mut chunks = Vec::new();
    let mut at = 8;
    while at < icns.len() {
        let kind = String::from_utf8(icns[at..at + 4].to_vec()).unwrap();
        let length = be_u32(icns, at + 4) as usize;
        chunks.push((kind, icns.get(at + 8..at + length).unwrap()));
        at += length;
    }
    chunks
}

/// Apple's run-length coding of an `ARGB` chunk, after its tag: a control
/// byte below 0x80 is followed by that many plus one literal bytes; 0x80
/// or above repeats the next byte the control minus 125 times. `None`
/// unless the runs give exactly `length` bytes.
fn unpack_runs(runs: &[u8], length: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(length);
    let mut at = 0;
    while at < runs.len() {
        let control = usize::from(runs[at]);
        if control < 0x80 {
            out.extend_from_slice(runs.get(at + 1..at + 2 + control)?);
            at += 2 + control;
        } else {
            out.extend(std::iter::repeat_n(*runs.get(at + 1)?, control - 125));
            at += 2;
        }
    }
    (out.len() == length).then_some(out)
}

#[test]
fn the_run_length_decoder_reads_literals_and_repeats() {
    // Three literals, then 9 three times, then 7 130 times.
    let runs = [0x02, 1, 2, 3, 0x80, 9, 0xff, 7];
    let mut expected = vec![1, 2, 3, 9, 9, 9];
    expected.extend([7; 130]);
    assert_eq!(unpack_runs(&runs, 136), Some(expected));
    assert_eq!(unpack_runs(&runs, 137), None);
    // A literal run cut short.
    assert_eq!(unpack_runs(&[0x03, 1, 2], 4), None);
}

#[test]
fn the_icns_holds_every_size() {
    let icns = read("Garim.icns");
    let chunks = icns_chunks(&icns);
    let mut kinds: Vec<&str> = chunks.iter().map(|(kind, _)| kind.as_str()).collect();
    kinds.sort_unstable();
    let mut expected: Vec<&str> = ICNS_PICTURES.iter().map(|(kind, _)| *kind).collect();
    expected.push("info");
    assert_eq!(kinds, expected);
    for (kind, side) in ICNS_PICTURES {
        let (_, data) = chunks.iter().find(|(found, _)| found == kind).unwrap();
        if matches!(kind, "ic04" | "ic05") {
            assert_eq!(&data[..4], b"ARGB", "{kind}");
        } else {
            assert_eq!(png_size(data), (side as u32, side as u32), "{kind}");
        }
    }
}

/// The alpha plane of each of the `.icns`'s ten pictures, with its type
/// and side. Of the `ARGB` chunks only the alpha plane, the first, is
/// read: their colour planes are straight, not premultiplied.
fn icns_alpha_planes() -> Vec<(&'static str, usize, Vec<u8>)> {
    let icns = read("Garim.icns");
    let chunks = icns_chunks(&icns);
    ICNS_PICTURES
        .into_iter()
        .map(|(kind, side)| {
            let (_, data) = chunks.iter().find(|(found, _)| found == kind).unwrap();
            let alpha = match data.strip_prefix(b"ARGB") {
                Some(runs) => {
                    let mut planes = unpack_runs(runs, 4 * side * side).unwrap();
                    planes.truncate(side * side);
                    planes
                }
                None => alpha_plane(&decoded_png(data).1),
            };
            (kind, side, alpha)
        })
        .collect()
}

/// Where a picture of `side` breaks the margin placement (the tile in
/// [side * 100/1024, side * 924/1024) on both axes): the corners and,
/// along the centre row and column, every pixel before
/// floor(side * 100/1024) and its mirror must be clear; the centre, and
/// the pixel at ceil(side * 110/1024) and its mirror, opaque; and the mean
/// alpha within the rounding bound of `expected_mean`.
fn margin_faults(side: usize, alpha: &[u8], expected_mean: f64) -> Vec<String> {
    let at = |x: usize, y: usize| alpha[y * side + x];
    let (last, half) = (side - 1, side / 2);
    let mut faults = Vec::new();
    let mut want = |x: usize, y: usize, value: u8| {
        if at(x, y) != value {
            faults.push(format!("({x}, {y}): {} not {value}", at(x, y)));
        }
    };
    for (x, y) in [(0, 0), (last, 0), (0, last), (last, last)] {
        want(x, y, 0);
    }
    want(half, half, 255);
    for x in 0..side * 100 / 1024 {
        for along in [x, last - x] {
            want(along, half, 0);
            want(half, along, 0);
        }
    }
    let start = (side * 110).div_ceil(1024);
    for along in [start, last - start] {
        want(along, half, 255);
        want(half, along, 255);
    }
    let mean = mean_alpha(alpha);
    if (mean - expected_mean).abs() > SHARE_TOLERANCE {
        faults.push(format!("mean alpha {mean} not {expected_mean}"));
    }
    faults
}

#[test]
fn the_icns_pictures_have_the_margin() {
    let expected_mean = master_mean() * (824.0 / 1024.0_f64).powi(2);
    for (kind, side, alpha) in icns_alpha_planes() {
        let faults = margin_faults(side, &alpha, expected_mean);
        assert!(faults.is_empty(), "{kind} ({side}): {faults:?}");
    }
}

#[test]
fn the_margin_check_catches_a_margin_too_narrow_or_too_wide() {
    let side = 64;
    // Opaque over [from, to) on both axes, clear elsewhere.
    let square = |from: usize, to: usize| -> Vec<u8> {
        let inside = |v: usize| (from..to).contains(&v);
        (0..side * side)
            .map(|i| {
                if inside(i % side) && inside(i / side) {
                    255
                } else {
                    0
                }
            })
            .collect()
    };
    // The placement itself: [6, 58) at 64 px.
    let right = square(6, 58);
    let right_mean = mean_alpha(&right);
    assert_eq!(
        margin_faults(side, &right, right_mean),
        Vec::<String>::new()
    );
    // No margin: the tile reaches the edge.
    let narrow = square(1, 63);
    assert!(!margin_faults(side, &narrow, mean_alpha(&narrow)).is_empty());
    // Too wide: the tile starts after ceil(64 * 110/1024) = 7.
    let wide = square(10, 54);
    assert!(!margin_faults(side, &wide, mean_alpha(&wide)).is_empty());
    // The right shape with the wrong share.
    assert!(!margin_faults(side, &right, right_mean + 0.01).is_empty());
}

/// The `(path, SHA-256)` rows of a `SOURCES.md`: table rows whose first
/// cell is a path in backticks and whose last backticked value is 64 hex
/// digits (the form `tray_artwork.rs` reads).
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
    recorded_hashes(&std::fs::read_to_string(icon_dir().join("SOURCES.md")).unwrap())
}

#[test]
fn the_hashes_in_sources_are_the_files() {
    let rows = recorded_rows();
    // The source, `export.py`, the master and the eight renders, the
    // `.ico`, the `.icns` and the folder's `.gitattributes`.
    assert_eq!(rows.len(), 1 + 1 + 1 + SIZES.len() + 2 + 1, "{rows:?}");
    assert_eq!(hash_mismatches(&icon_dir(), &rows), Vec::<String>::new());
}

#[test]
fn a_changed_byte_a_missing_file_or_a_missing_row_is_caught() {
    // A fixed name is safe: only this test uses it, and each checkout has
    // its own target directory.
    let copy = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("icon-hash-check");
    let _ = std::fs::remove_dir_all(&copy);
    std::fs::create_dir_all(&copy).unwrap();
    for entry in std::fs::read_dir(icon_dir()).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), copy.join(entry.file_name())).unwrap();
    }
    let rows: Vec<(String, String)> = recorded_rows()
        .into_iter()
        .filter(|(path, _)| path != "garim.ico")
        .collect();
    let changed = copy.join("garim-16.png");
    let mut bytes = std::fs::read(&changed).unwrap();
    bytes[100] ^= 1;
    std::fs::write(&changed, bytes).unwrap();
    std::fs::remove_file(copy.join("garim-20.png")).unwrap();
    let mut wrong = hash_mismatches(&copy, &rows);
    std::fs::remove_dir_all(&copy).unwrap();
    wrong.sort();
    assert_eq!(
        wrong,
        [
            "garim-16.png: hash differs",
            "garim-20.png: missing",
            "garim.ico: no row",
        ]
    );
}

/// What `SOURCES.md`'s text lacks or claims wrongly. Phrases are searched
/// with every run of whitespace, line ends included, as one space, so a
/// phrase broken across lines (LF or CRLF) is found.
fn sources_faults(text: &str) -> Vec<String> {
    const REQUIRED: [&str; 9] = [
        "OpenAI",
        "generated image",
        "not a hand-drawn one",
        "We hereby assign to you all our right, title, and interest, if any, in and to Output.",
        "https://openai.com/policies/terms-of-use/",
        "effective 2026-01-01",
        "We do not claim any ownership rights to your Content.",
        "https://www.adobe.com/legal/terms.html",
        "to the extent that the file is subject to copyright",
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
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut faults = Vec::new();
    for phrase in REQUIRED {
        if !joined.contains(phrase) {
            faults.push(format!("lacks {phrase:?}"));
        }
    }
    for phrase in FORBIDDEN {
        if joined.contains(phrase) {
            faults.push(format!("says {phrase:?}"));
        }
    }
    if text.lines().any(|line| line.starts_with("Copyright")) {
        faults.push("a line starts with Copyright".to_owned());
    }
    faults
}

#[test]
fn sources_states_the_origin_and_claims_no_hand_drawing() {
    let text = std::fs::read_to_string(icon_dir().join("SOURCES.md")).unwrap();
    assert_eq!(sources_faults(&text), Vec::<String>::new());
}

#[test]
fn the_sources_check_catches_a_hand_drawing_claim_and_a_copyright_line() {
    let text = std::fs::read_to_string(icon_dir().join("SOURCES.md")).unwrap();
    let crlf = text.replace('\n', "\r\n");
    assert_eq!(sources_faults(&crlf), Vec::<String>::new());
    let claimed = format!("{text}\nThe icon is our own\r\ndrawing.\n");
    assert_eq!(sources_faults(&claimed), ["says \"own drawing\""]);
    let copyright = format!("{text}\nCopyright 2026 someone\n");
    assert_eq!(sources_faults(&copyright), ["a line starts with Copyright"]);
    let sign = format!("{text}\n© 2026 someone\n");
    assert_eq!(sources_faults(&sign), ["says \"©\""]);
    assert_eq!(sources_faults("A picture.").len(), 9);
}
