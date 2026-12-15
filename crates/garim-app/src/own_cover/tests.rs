// SPDX-License-Identifier: GPL-3.0-or-later
//! Tests of the reader and the stored copy. Pictures are synthetic: PNGs
//! built here with the `png` encoder, JPEGs from
//! `tests/fixtures/own_cover/` (`tests/fixtures/SOURCES.md`). Every file
//! is written under a unique directory in the system's temp directory,
//! removed by [`Scratch`]; no test touches the real configuration
//! directory.

use std::io::{self, Read};

use png::{BitDepth, ColorType};

use super::*;
use crate::test_log::warnings_during;

/// A PNG of `width` x `height` in `colour` at `depth`, its rows `data`.
fn png_of(width: u32, height: u32, colour: ColorType, depth: BitDepth, data: &[u8]) -> Vec<u8> {
    encode(width, height, colour, depth, data, |_| {})
}

/// As [`png_of`], with `more` applied to the encoder before the header.
fn encode(
    width: u32,
    height: u32,
    colour: ColorType,
    depth: BitDepth,
    data: &[u8],
    more: impl FnOnce(&mut png::Encoder<'static, &mut Vec<u8>>),
) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(colour);
    encoder.set_depth(depth);
    more(&mut encoder);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(data).unwrap();
    writer.finish().unwrap();
    bytes
}

fn rgba_png(side: u32, rgba: &[u8]) -> Vec<u8> {
    png_of(side, side, ColorType::Rgba, BitDepth::Eight, rgba)
}

/// The zlib stream of `data` in stored (uncompressed) blocks.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = data.chunks(0xFFFF).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        out.push(u8::from(i + 1 == chunks.len()));
        let len = u16::try_from(chunk.len()).unwrap();
        out.extend(len.to_le_bytes());
        out.extend((!len).to_le_bytes());
        out.extend(*chunk);
    }
    let (mut a, mut b) = (1u32, 0u32);
    for byte in data {
        a = (a + u32::from(*byte)) % 65521;
        b = (b + a) % 65521;
    }
    out.extend(((b << 16) | a).to_be_bytes());
    out
}

/// An 8x8 RGBA PNG, Adam7-interlaced, whose pixel (x, y) is `pixel(x, y)`.
/// The encoder writes no interlaced data, so the passes are laid out here.
fn interlaced_png(pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    const PASSES: [(u32, u32, u32, u32); 7] = [
        (0, 0, 8, 8),
        (4, 0, 8, 8),
        (0, 4, 4, 8),
        (2, 0, 4, 4),
        (0, 2, 2, 4),
        (1, 0, 2, 2),
        (0, 1, 1, 2),
    ];
    let mut raw = Vec::new();
    for (x0, y0, dx, dy) in PASSES {
        for y in (y0..8).step_by(dy as usize) {
            raw.push(0);
            for x in (x0..8).step_by(dx as usize) {
                raw.extend(pixel(x, y));
            }
        }
    }
    let mut info = png::Info::with_size(8, 8);
    info.color_type = ColorType::Rgba;
    info.bit_depth = BitDepth::Eight;
    info.interlaced = true;
    let mut bytes = Vec::new();
    let encoder = png::Encoder::with_info(&mut bytes, info).unwrap();
    let mut writer = encoder.write_header().unwrap();
    writer
        .write_chunk(png::chunk::IDAT, &zlib_stored(&raw))
        .unwrap();
    writer.finish().unwrap();
    bytes
}

fn read_bytes(bytes: &[u8]) -> Result<Square, Refused> {
    read(bytes)
}

/// `rgba` of every pixel, opaque `[r, g, b]` repeated.
fn opaque(pixels: &[[u8; 3]]) -> Vec<u8> {
    pixels
        .iter()
        .flat_map(|&[r, g, b]| [r, g, b, 0xFF])
        .collect()
}

#[test]
fn a_png_of_each_colour_type_and_depth_becomes_rgba8() {
    let cases: [(&str, Vec<u8>, Vec<u8>); 7] = [
        (
            "grey 8",
            png_of(
                2,
                2,
                ColorType::Grayscale,
                BitDepth::Eight,
                &[10, 20, 30, 40],
            ),
            opaque(&[[10; 3], [20; 3], [30; 3], [40; 3]]),
        ),
        (
            "grey 4",
            png_of(2, 2, ColorType::Grayscale, BitDepth::Four, &[0x0F, 0x83]),
            opaque(&[[0; 3], [255; 3], [136; 3], [51; 3]]),
        ),
        (
            "grey and alpha",
            png_of(
                2,
                2,
                ColorType::GrayscaleAlpha,
                BitDepth::Eight,
                &[10, 1, 20, 128, 30, 255, 40, 7],
            ),
            vec![
                10, 10, 10, 1, 20, 20, 20, 128, 30, 30, 30, 255, 40, 40, 40, 7,
            ],
        ),
        (
            "rgb 8",
            png_of(
                2,
                2,
                ColorType::Rgb,
                BitDepth::Eight,
                &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12],
            ),
            opaque(&[[1, 2, 3], [4, 5, 6], [7, 8, 9], [10, 11, 12]]),
        ),
        (
            "rgba 8",
            rgba_png(2, &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]),
            vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
        ),
        (
            "palette with tRNS",
            encode(
                2,
                2,
                ColorType::Indexed,
                BitDepth::Eight,
                &[0, 1, 1, 0],
                |e| {
                    e.set_palette(vec![200, 100, 50, 5, 6, 7]);
                    e.set_trns(vec![100]);
                },
            ),
            vec![
                200, 100, 50, 100, 5, 6, 7, 255, 5, 6, 7, 255, 200, 100, 50, 100,
            ],
        ),
        (
            "rgb 16",
            png_of(
                2,
                2,
                ColorType::Rgb,
                BitDepth::Sixteen,
                &[
                    1, 0xFF, 2, 0xFF, 3, 0xFF, 4, 0, 5, 0, 6, 0, 7, 1, 8, 1, 9, 1, 10, 2, 11, 2,
                    12, 2,
                ],
            ),
            opaque(&[[1, 2, 3], [4, 5, 6], [7, 8, 9], [10, 11, 12]]),
        ),
    ];
    for (name, bytes, expected) in cases {
        let square = read_bytes(&bytes).unwrap_or_else(|kind| panic!("{name}: {kind:?}"));
        assert_eq!(square.side(), 2, "{name}");
        assert_eq!(square.rgba(), expected.as_slice(), "{name}");
    }
    let pixel = |x: u32, y: u32| [x as u8 * 30, y as u8 * 30, 7, 0xFF];
    let square = read_bytes(&interlaced_png(pixel)).unwrap();
    assert_eq!(square.side(), 8);
    let expected: Vec<u8> = (0..8)
        .flat_map(|y| (0..8).flat_map(move |x| pixel(x, y)))
        .collect();
    assert_eq!(square.rgba(), expected.as_slice(), "interlaced");
}

#[test]
fn an_animated_png_gives_its_still() {
    let (first, second) = ([9, 8, 7, 255], [1, 2, 3, 255]);
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 2, 2);
    encoder.set_color(ColorType::Rgba);
    encoder.set_depth(BitDepth::Eight);
    encoder.set_animated(2, 0).unwrap();
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&first.repeat(4)).unwrap();
    writer.write_image_data(&second.repeat(4)).unwrap();
    writer.finish().unwrap();
    assert_eq!(read_bytes(&bytes).unwrap().rgba(), first.repeat(4));
}

#[test]
fn a_wide_photograph_is_cropped_to_its_centre() {
    let (left, middle, right) = ([200, 0, 0], [0, 200, 0], [0, 0, 200]);
    let row: Vec<[u8; 3]> = (0..30)
        .map(|x| match x {
            0..10 => left,
            10..20 => middle,
            _ => right,
        })
        .collect();
    let pixels: Vec<[u8; 3]> = (0..10).flat_map(|_| row.iter().copied()).collect();
    let square = read_bytes(&png_of(
        30,
        10,
        ColorType::Rgba,
        BitDepth::Eight,
        &opaque(&pixels),
    ))
    .unwrap();
    assert_eq!(square.side(), 10);
    assert_eq!(square.rgba(), opaque(&[middle; 100]));
}

/// A PNG's signature and header chunk for `width` x 1, and nothing after:
/// a decoder that went on to the pixels would find the file cut short.
fn png_header_only(width: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, 1);
    encoder.set_color(ColorType::Rgba);
    encoder.set_depth(BitDepth::Eight);
    drop(encoder.write_header().unwrap());
    // Signature (8) and IHDR (4 length, 4 type, 13 data, 4 CRC).
    bytes.truncate(33);
    bytes
}

#[test]
fn a_4097_wide_png_header_is_refused_before_its_pixels() {
    assert_eq!(read_bytes(&png_header_only(4097)), Err(Refused::TooWide));
    // The same bytes at the limit are a file cut short: the kind above
    // shows that the size was refused before any pixel was asked for.
    assert_eq!(
        read_bytes(&png_header_only(4096)),
        Err(Refused::NotAPicture)
    );
    let tall = png_of(1, 4097, ColorType::Grayscale, BitDepth::One, &[0; 4097]);
    assert_eq!(read_bytes(&tall), Err(Refused::TooWide));
}

/// A reader that never ends, and panics when asked for more than
/// `MAX_BYTES + 2` bytes in all: a reader that does not stop at its bound
/// fails rather than hangs.
struct Endless {
    given: u64,
}

impl Read for Endless {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let asked = self.given + buf.len() as u64;
        assert!(asked <= MAX_BYTES + 2, "asked for {asked} bytes");
        buf.fill(0x89);
        self.given = asked;
        Ok(buf.len())
    }
}

#[test]
fn an_endless_stream_is_refused_after_the_limit() {
    assert_eq!(read(Endless { given: 0 }), Err(Refused::TooLarge));
}

#[test]
fn a_stream_of_exactly_the_limit_is_read() {
    let mut bytes = rgba_png(1, &[1, 2, 3, 255]);
    let padded = usize::try_from(MAX_BYTES).unwrap();
    bytes.resize(padded, 0);
    assert_eq!(read_bytes(&bytes).map(|it| it.side()), Ok(1));
    bytes.push(0);
    assert_eq!(read_bytes(&bytes), Err(Refused::TooLarge));
}

/// A reader that fails.
struct Failing;

impl Read for Failing {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("unreadable"))
    }
}

#[test]
fn an_io_error_is_unreadable() {
    assert_eq!(read(Failing), Err(Refused::Unreadable));
}

#[test]
fn a_truncated_file_is_not_a_picture() {
    let bytes = rgba_png(4, &[7; 64]);
    for cut in [bytes.len() / 2, bytes.len() - 13, 9] {
        assert_eq!(
            read_bytes(&bytes[..cut]),
            Err(Refused::NotAPicture),
            "{cut}"
        );
    }
    let jpeg = fixture("baseline.jpg");
    assert_eq!(
        read_bytes(&jpeg[..jpeg.len() / 2]),
        Err(Refused::NotAPicture)
    );
}

#[test]
fn other_bytes_are_not_a_picture() {
    for bytes in [&b""[..], b"GIF89a", b"\x89PNG", b"\xFF\xD8", b"hello"] {
        assert_eq!(read_bytes(bytes), Err(Refused::NotAPicture), "{bytes:?}");
    }
}

#[test]
fn a_fully_transparent_picture_is_empty() {
    assert_eq!(read_bytes(&rgba_png(3, &[0; 36])), Err(Refused::Empty));
    let clear_red = [255, 0, 0, 0].repeat(9);
    assert_eq!(read_bytes(&rgba_png(3, &clear_red)), Err(Refused::Empty));
}

#[test]
fn a_picture_with_one_opaque_pixel_is_accepted() {
    let mut rgba = [0, 0, 0, 0].repeat(25);
    rgba[48..52].copy_from_slice(&[1, 2, 3, 255]);
    let square = read_bytes(&rgba_png(5, &rgba)).unwrap();
    assert_eq!((square.side(), square.rgba()), (5, rgba.as_slice()));
}

#[test]
fn a_refusal_logs_one_warning_with_its_kind_only() {
    let (result, warnings) = warnings_during(|| read_bytes(b"hello"));
    assert_eq!(result, Err(Refused::NotAPicture));
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("NotAPicture"), "{warnings:?}");
    let (_, warnings) = warnings_during(|| read_bytes(&rgba_png(1, &[1, 2, 3, 255])));
    assert_eq!(warnings, Vec::<String>::new());
}

/// The bytes of `tests/fixtures/own_cover/<name>`.
fn fixture(name: &str) -> Vec<u8> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/own_cover")
        .join(name);
    std::fs::read(path).unwrap()
}

#[test]
fn a_jpeg_becomes_an_opaque_square() {
    // 32x20 in three blocks (red, green, blue: x below 8, below 24, the
    // rest); the centre square is x 6 to 25.
    for name in ["baseline.jpg", "progressive.jpg", "cmyk.jpg"] {
        let square = read_bytes(&fixture(name)).unwrap_or_else(|kind| panic!("{name}: {kind:?}"));
        assert_eq!(square.side(), 20, "{name}");
        assert_eq!(square.rgba().len(), 20 * 20 * 4, "{name}");
        let opaque = square
            .rgba()
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| px[3] == 0xFF);
        assert!(opaque, "{name}");
    }
    for name in ["baseline.jpg", "progressive.jpg"] {
        let square = read_bytes(&fixture(name)).unwrap();
        let centre = &square.rgba()[4 * (10 * 20 + 10)..][..3];
        let green = [30, 180, 60];
        let near = centre
            .iter()
            .zip(green)
            .all(|(&got, want)| got.abs_diff(want) <= 12);
        assert!(near, "{name}: {centre:?}");
    }
    // The CMYK copy went through a colour profile on its way in, so its
    // green is not the source's: green is the dominant channel at the
    // centre, ahead of red and of blue by at least `CMYK_MARGIN`. Measured
    // once (2026-12-15, zune-jpeg 0.5.15): the centre decodes to
    // (77, 253, 17), green ahead by 176; the margin leaves room for a
    // decoder's rounding and none for a shifted or missing channel.
    const CMYK_MARGIN: u8 = 120;
    let square = read_bytes(&fixture("cmyk.jpg")).unwrap();
    let centre = &square.rgba()[4 * (10 * 20 + 10)..];
    let (red, green, blue) = (centre[0], centre[1], centre[2]);
    let ahead = green.saturating_sub(red.max(blue));
    assert!(ahead >= CMYK_MARGIN, "cmyk.jpg: {red}, {green}, {blue}");
}

/// `jpeg` up to the end of its first scan header, with the frame header's
/// width set to `width`: every table a scan needs, and no scan data.
fn jpeg_headers_only(jpeg: &[u8], width: u16) -> Vec<u8> {
    let mut out = jpeg[..2].to_vec();
    let mut at = 2;
    loop {
        let marker = jpeg[at + 1];
        let length = usize::from(u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]));
        let mut segment = jpeg[at..at + 2 + length].to_vec();
        if marker == 0xC0 {
            segment[7..9].copy_from_slice(&width.to_be_bytes());
        }
        out.extend(segment);
        if marker == 0xDA {
            return out;
        }
        at += 2 + length;
    }
}

#[test]
fn a_4097_wide_jpeg_header_is_too_wide_not_a_broken_file() {
    let jpeg = fixture("baseline.jpg");
    let wide = jpeg_headers_only(&jpeg, 4097);
    assert_eq!(read_bytes(&wide), Err(Refused::TooWide));
    // At the limit the same bytes pass the check and fail as a file with no
    // scan data: the kind above is the size's, not the decoder's.
    let at_limit = jpeg_headers_only(&jpeg, 4096);
    assert_eq!(read_bytes(&at_limit), Err(Refused::NotAPicture));
    // Bytes that end after the frame header never reach a scan header.
    let sof = wide.windows(2).position(|it| it == [0xFF, 0xC0]).unwrap();
    assert_eq!(read_bytes(&wide[..sof + 19]), Err(Refused::NotAPicture));
}

/// A unique directory, removed with everything in it when dropped.
struct Scratch(std::path::PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "garim-own-cover-test-{}-{unique}-{name}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn copy(&self) -> std::path::PathBuf {
        self.0.join("own-cover.png")
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        #[cfg(unix)]
        set_mode(&self.0, 0o755);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn set_mode(path: &std::path::Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
}

/// A square of `side` whose pixels vary, some of them transparent.
fn varied(side: u32) -> Square {
    let rgba = (0..side * side * 4).map(|i| (i * 7 % 251) as u8).collect();
    Square::new(side, rgba).unwrap()
}

#[test]
fn the_copy_round_trips_byte_for_byte() {
    let scratch = Scratch::new("round-trip");
    for side in [1, 2, 37, 512] {
        let square = varied(side);
        save(&scratch.0, &square).unwrap();
        assert_eq!(load(&scratch.0), Some(square), "{side}");
    }
}

#[test]
fn save_makes_a_missing_directory() {
    let scratch = Scratch::new("missing-dir");
    let dir = scratch.0.join("garim");
    save(&dir, &varied(3)).unwrap();
    assert_eq!(load(&dir), Some(varied(3)));
}

#[test]
fn a_missing_copy_is_none_without_a_warning() {
    let scratch = Scratch::new("missing");
    let (loaded, warnings) = warnings_during(|| load(&scratch.0));
    assert_eq!(loaded, None);
    assert_eq!(warnings, Vec::<String>::new());
}

/// `load` of a copy holding `bytes`: `None` with exactly one warning, which
/// names no path.
fn refused_copy(bytes: &[u8]) {
    let scratch = Scratch::new("refused");
    std::fs::write(scratch.copy(), bytes).unwrap();
    let (loaded, warnings) = warnings_during(|| load(&scratch.0));
    assert_eq!(loaded, None);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(!warnings[0].contains("own-cover"), "{warnings:?}");
}

#[test]
fn a_tampered_copy_4096_by_1_is_refused() {
    refused_copy(&png_of(
        4096,
        1,
        ColorType::Rgba,
        BitDepth::Eight,
        &[9; 4096 * 4],
    ));
    refused_copy(&png_of(2, 1, ColorType::Rgba, BitDepth::Eight, &[9; 8]));
}

#[test]
fn a_copy_that_is_not_rgba8_is_refused() {
    refused_copy(&png_of(2, 2, ColorType::Rgb, BitDepth::Eight, &[9; 12]));
    refused_copy(&png_of(2, 2, ColorType::Rgba, BitDepth::Sixteen, &[9; 32]));
    refused_copy(&png_of(
        2,
        2,
        ColorType::GrayscaleAlpha,
        BitDepth::Eight,
        &[9; 8],
    ));
    refused_copy(&interlaced_png(|_, _| [1, 2, 3, 255]));
    refused_copy(b"not a png");
    refused_copy(&fixture("baseline.jpg"));
}

#[test]
fn a_copy_larger_than_512_is_refused() {
    refused_copy(&rgba_png(513, &[9; 513 * 513 * 4]));
}

#[test]
fn save_leaves_no_sibling_file() {
    let scratch = Scratch::new("no-sibling");
    save(&scratch.0, &varied(4)).unwrap();
    assert_eq!(scratch.names(), ["own-cover.png"]);
    save(&scratch.0, &varied(5)).unwrap();
    assert_eq!(scratch.names(), ["own-cover.png"]);
}

/// A save that cannot complete leaves what was there and no sibling: when
/// the rename fails (the copy's name is a directory that is not empty),
/// and in a directory that cannot be written (the sibling cannot be made).
#[test]
fn a_failed_rename_leaves_the_old_copy() {
    let scratch = Scratch::new("failed-rename");
    std::fs::create_dir(scratch.copy()).unwrap();
    std::fs::write(scratch.copy().join("kept"), "x").unwrap();
    assert!(save(&scratch.0, &varied(2)).is_err());
    assert_eq!(scratch.names(), ["own-cover.png"]);
    assert!(scratch.copy().join("kept").exists());
    #[cfg(unix)]
    {
        let scratch = Scratch::new("unwritable");
        save(&scratch.0, &varied(2)).unwrap();
        let before = std::fs::read(scratch.copy()).unwrap();
        set_mode(&scratch.0, 0o555);
        let result = save(&scratch.0, &varied(3));
        set_mode(&scratch.0, 0o755);
        assert!(result.is_err());
        assert_eq!(std::fs::read(scratch.copy()).unwrap(), before);
        assert_eq!(scratch.names(), ["own-cover.png"]);
    }
}

#[test]
fn a_left_over_sibling_is_removed_at_the_next_save_and_at_load() {
    let own = format!("own-cover.png.{}.tmp", std::process::id());
    let left = [
        "own-cover.png.1.tmp",
        "own-cover.png.987654.tmp",
        own.as_str(),
    ];
    let unrelated = [
        "own-cover.png.x1.tmp",
        "other.png.1.tmp",
        "own-cover.png..tmp",
    ];
    let scratch = Scratch::new("left-over");
    for name in left.iter().chain(&unrelated) {
        std::fs::write(scratch.0.join(name), "a copy of a picture").unwrap();
    }
    save(&scratch.0, &varied(2)).unwrap();
    let mut expected: Vec<&str> = unrelated.to_vec();
    expected.push("own-cover.png");
    expected.sort_unstable();
    assert_eq!(scratch.names(), expected);
    for name in &left[..2] {
        std::fs::write(scratch.0.join(name), "a copy of a picture").unwrap();
    }
    assert_eq!(load(&scratch.0), Some(varied(2)));
    assert_eq!(scratch.names(), expected);
    // With no copy at all, too.
    std::fs::remove_file(scratch.copy()).unwrap();
    std::fs::write(scratch.0.join(left[0]), "x").unwrap();
    assert_eq!(load(&scratch.0), None);
    assert!(!scratch.0.join(left[0]).exists());
}

#[test]
fn remove_of_a_missing_file_is_ok() {
    let scratch = Scratch::new("remove");
    assert!(remove(&scratch.0).is_ok());
    save(&scratch.0, &varied(2)).unwrap();
    assert!(remove(&scratch.0).is_ok());
    assert_eq!(scratch.names(), Vec::<String>::new());
    assert_eq!(load(&scratch.0), None);
}

/// `load` in `scratch`, which must give `None` with exactly one warning.
fn refused_in(scratch: &Scratch) {
    let (loaded, warnings) = warnings_during(|| load(&scratch.0));
    assert_eq!(loaded, None);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
}

/// What is not a regular file is refused before it is opened: a FIFO's
/// open would wait for a writer for ever (a hang here is this test
/// failing), and a link could name any file.
#[test]
fn a_copy_that_is_not_a_regular_file_is_refused_without_opening_it() {
    let scratch = Scratch::new("directory");
    std::fs::create_dir(scratch.copy()).unwrap();
    refused_in(&scratch);
    #[cfg(unix)]
    {
        let scratch = Scratch::new("fifo");
        let made = std::process::Command::new("mkfifo")
            .arg(scratch.copy())
            .status()
            .unwrap();
        assert!(made.success());
        refused_in(&scratch);
        let scratch = Scratch::new("link");
        save(&scratch.0, &varied(2)).unwrap();
        let target = scratch.0.join("elsewhere.png");
        std::fs::rename(scratch.copy(), &target).unwrap();
        std::os::unix::fs::symlink(&target, scratch.copy()).unwrap();
        refused_in(&scratch);
    }
}

#[test]
fn a_square_is_made_only_in_its_shape() {
    assert!(Square::new(1, vec![0; 4]).is_some());
    assert!(Square::new(512, vec![0; 512 * 512 * 4]).is_some());
    assert!(Square::new(0, Vec::new()).is_none());
    assert!(Square::new(513, vec![0; 513 * 513 * 4]).is_none());
    assert!(Square::new(2, vec![0; 15]).is_none());
    assert!(Square::new(2, vec![0; 17]).is_none());
}

/// The side is checked before any arithmetic on it, so a side whose
/// square overflows a 32-bit `usize` is refused, not wrapped or panicked
/// on. (On a 64-bit machine the arithmetic cannot overflow, so this holds
/// with either order; it states the contract.)
#[test]
fn a_huge_side_is_refused_without_arithmetic() {
    assert!(Square::new(u32::MAX, Vec::new()).is_none());
    assert!(Square::new(65_536, Vec::new()).is_none());
}

/// A panic inside a decoder is a refusal, not a crash. The test's own
/// panic message ("decoder") appears in the test output through the
/// default hook; that is expected.
#[test]
fn a_decoder_that_panics_is_not_a_picture() {
    let result = decoded(|| -> Result<(), Refused> { panic!("decoder") });
    assert_eq!(result, Err(Refused::NotAPicture));
}

/// The input CI's fuzz run found (`tests/fixtures/SOURCES.md`): on
/// x86-64 with AVX2 the pinned `zune-jpeg` 0.5.15 panics on it (a
/// component's stride computed from a running maximum of the sampling
/// factors, `idct/avx2.rs:246`), which is red without the guard. On
/// aarch64 (an Apple M-series Mac, 2026-12-15) it panics too, in the
/// scalar path (`idct/scalar.rs:37`, "range end index 8 out of range for
/// slice of length 0"). Another build of the decoder might return a
/// garbled picture instead, so the test allows a refusal or a picture of
/// the reader's shape, and requires the refusal under x86-64 with AVX2.
#[test]
fn the_fuzz_found_jpeg_is_refused_without_a_panic() {
    let result = read_bytes(&fixture("fuzz-idct-stride.jpg"));
    match &result {
        Err(kind) => assert_eq!(*kind, Refused::NotAPicture),
        Ok(square) => {
            let side = square.side();
            assert!((1..=512).contains(&side), "{side}");
            let pixels = side as usize;
            assert_eq!(square.rgba().len(), pixels * pixels * 4);
        }
    }
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        assert_eq!(result.map(|it| it.side()), Err(Refused::NotAPicture));
    }
}
