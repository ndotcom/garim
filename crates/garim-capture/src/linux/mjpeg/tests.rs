// SPDX-License-Identifier: GPL-3.0-or-later
//! The marker and the decode on the synthetic fixtures of
//! `tests/fixtures/SOURCES.md`. The fixtures carry the standard Huffman
//! tables; a camera's frame without them is made by removing their `DHT`
//! segments.

use proptest::prelude::*;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

use super::*;
use crate::convert::{ColourRange, SourcePlanes};

pub(crate) const BANDS_420: &[u8] =
    include_bytes!("../../../tests/fixtures/mjpeg_bands_64x16_420.jpg");
pub(crate) const BANDS_422_RESTART: &[u8] =
    include_bytes!("../../../tests/fixtures/mjpeg_bands_64x16_422_restart.jpg");
pub(crate) const BANDS_720P: &[u8] =
    include_bytes!("../../../tests/fixtures/mjpeg_bands_1280x720_422.jpg");

pub(crate) fn size(width: u32, height: u32) -> FrameSize {
    FrameSize::new(width, height).unwrap()
}

/// The segments of `jpeg` before its scan, as (start, end) byte ranges.
fn header_segments(jpeg: &[u8]) -> Vec<(usize, usize, u8)> {
    let mut segments = Vec::new();
    let mut at = 2;
    loop {
        assert_eq!(jpeg[at], 0xFF, "a segment starts at {at}");
        let marker = jpeg[at + 1];
        let length = usize::from(u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]));
        segments.push((at, at + 2 + length, marker));
        if marker == 0xDA {
            return segments;
        }
        at += 2 + length;
    }
}

/// `jpeg` without its `DHT` segments, as most UVC cameras send a frame.
pub(crate) fn without_tables(jpeg: &[u8]) -> Vec<u8> {
    let mut out = jpeg.to_vec();
    for (start, end, marker) in header_segments(jpeg).into_iter().rev() {
        if marker == 0xC4 {
            out.drain(start..end);
        }
    }
    assert_ne!(out.len(), jpeg.len(), "the fixture had tables");
    out
}

/// `jpeg` with its frame header claiming `width` × `height`.
pub(crate) fn claiming(jpeg: &[u8], width: u16, height: u16) -> Vec<u8> {
    let mut out = jpeg.to_vec();
    let (start, ..) = (header_segments(jpeg).into_iter())
        .find(|(.., marker)| *marker == 0xC0)
        .unwrap();
    out[start + 5..start + 7].copy_from_slice(&height.to_be_bytes());
    out[start + 7..start + 9].copy_from_slice(&width.to_be_bytes());
    out
}

/// The decoder for a camera granted `size`, with room for `jpeg` and
/// 64 bytes more.
fn decoder_for(size: FrameSize, jpeg: &[u8]) -> Decoder {
    Decoder::new(size, u32::try_from(jpeg.len() + 64).unwrap()).unwrap()
}

/// The BGRA bytes `Decoder` makes of `jpeg` at `size`, or `None`.
fn decoded(size: FrameSize, jpeg: &[u8]) -> Option<Vec<u8>> {
    let mut decoder = decoder_for(size, jpeg);
    let picture = decoder.decode(jpeg)?;
    assert_eq!(picture.size, size);
    assert_eq!(picture.range, ColourRange::Full);
    assert_eq!(picture.matrix, None);
    match picture.planes {
        SourcePlanes::Bgra(plane) => {
            assert_eq!(plane.stride, size.width() as usize * 4);
            Some(plane.bytes.to_vec())
        }
        _ => panic!("not BGRA"),
    }
}

/// What `zune-jpeg` alone makes of `jpeg` (lenient, no marker).
fn reference(jpeg: &[u8]) -> Vec<u8> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::BGRA);
    JpegDecoder::new_with_options(ZCursor::new(jpeg), options)
        .decode()
        .unwrap()
}

fn small() -> FrameSize {
    size(64, 16)
}

fn hd() -> FrameSize {
    size(1280, 720)
}

// --- the marker ------------------------------------------------------------

#[test]
fn the_marker_follows_the_start_of_image_marker() {
    let mut scratch = [0; 16];
    let marked = with_marker(&[0xFF, 0xD8, 1, 2, 3], &mut scratch).unwrap();
    let expected = [
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x07, b'A', b'V', b'I', b'1', 0x00, 1, 2, 3,
    ];
    assert_eq!(marked, expected);
}

#[test]
fn a_frame_that_does_not_fit_the_scratch_buffer_gets_no_marker() {
    let mut scratch = [0; 13];
    assert_eq!(with_marker(&[0xFF, 0xD8, 1, 2, 3], &mut scratch), None);
    let mut exact = [0; 14];
    assert!(with_marker(&[0xFF, 0xD8, 1, 2, 3], &mut exact).is_some());
}

proptest! {
    #[test]
    fn the_marker_adds_nine_bytes_and_keeps_the_frame(
        frame in prop::collection::vec(any::<u8>(), 0..64),
        soi in any::<bool>(),
    ) {
        let mut frame = frame;
        if soi {
            frame.splice(0..0, SOI);
        }
        let mut scratch = vec![0; 128];
        match with_marker(&frame, &mut scratch) {
            Some(marked) => {
                prop_assert!(frame.starts_with(&SOI));
                prop_assert_eq!(marked.len(), frame.len() + 9);
                let mut back = marked[..2].to_vec();
                back.extend_from_slice(&marked[11..]);
                prop_assert_eq!(back, frame);
            }
            None => prop_assert!(!frame.starts_with(&SOI)),
        }
    }
}

// --- the decode ------------------------------------------------------------

#[test]
fn a_frame_without_tables_decodes_with_the_marker() {
    let bare = without_tables(BANDS_420);
    assert_eq!(decoded(small(), &bare), Some(reference(BANDS_420)));
}

#[test]
fn a_frame_with_its_own_tables_decodes_the_same_with_the_marker() {
    assert_eq!(decoded(small(), BANDS_420), Some(reference(BANDS_420)));
}

#[test]
fn a_frame_that_already_has_avi1_decodes() {
    let mut scratch = vec![0; BANDS_420.len() + 9];
    let marked = with_marker(&without_tables(BANDS_420), &mut scratch)
        .unwrap()
        .to_vec();
    assert_eq!(decoded(small(), &marked), Some(reference(BANDS_420)));
}

#[test]
fn a_422_frame_with_restart_markers_decodes() {
    let bare = without_tables(BANDS_422_RESTART);
    assert_eq!(decoded(small(), &bare), Some(reference(BANDS_422_RESTART)));
}

#[test]
fn the_picture_is_bgra() {
    let pixels = decoded(small(), BANDS_420).unwrap();
    // The centre of each band (red, green, blue, white), row 8. JPEG at
    // quality 75 moves a saturated flat colour by a few levels.
    for (band, bgr) in [[0, 0, 255], [0, 255, 0], [255, 0, 0], [255, 255, 255]]
        .into_iter()
        .enumerate()
    {
        let x = band * 16 + 8;
        let at = (8 * 64 + x) * 4;
        let pixel = &pixels[at..at + 4];
        for (got, want) in pixel[..3].iter().zip(bgr) {
            assert!(got.abs_diff(want) <= 24, "band {band}: {pixel:?}");
        }
        assert_eq!(pixel[3], 255);
    }
}

#[test]
fn a_truncated_frame_is_skipped() {
    // Cut halfway: the scan ends where an MCU row starts.
    let bare = without_tables(BANDS_720P);
    assert!(decoded(hd(), &bare).is_some());
    assert_eq!(decoded(hd(), &bare[..bare.len() / 2]), None);
    let small_bare = without_tables(BANDS_422_RESTART);
    assert_eq!(decoded(small(), &small_bare[..small_bare.len() / 2]), None);
}

#[test]
fn a_frame_cut_inside_its_header_is_skipped() {
    let bare = without_tables(BANDS_420);
    let (_, sos_end, _) = *header_segments(&bare).last().unwrap();
    for cut in [2, 4, 20, sos_end - 1, sos_end] {
        assert_eq!(decoded(small(), &bare[..cut]), None, "cut at {cut}");
    }
}

#[test]
fn a_frame_with_padding_after_the_end_marker_decodes() {
    let mut padded = without_tables(BANDS_420);
    padded.extend_from_slice(&[0; 40]);
    assert_eq!(decoded(small(), &padded), Some(reference(BANDS_420)));
}

#[test]
fn a_frame_without_an_end_marker_decodes() {
    let bare = without_tables(BANDS_420);
    assert_eq!(bare[bare.len() - 2..], [0xFF, 0xD9]);
    let cut = &bare[..bare.len() - 2];
    assert_eq!(decoded(small(), cut), Some(reference(BANDS_420)));
}

#[test]
fn a_frame_of_another_size_is_skipped() {
    let bare = without_tables(BANDS_420);
    // Smaller than granted: the size check; larger: the decoder's limits.
    assert_eq!(decoded(size(128, 16), &bare), None);
    assert_eq!(decoded(size(64, 32), &bare), None);
    assert_eq!(decoded(size(32, 16), &bare), None);
    assert_eq!(decoded(size(64, 8), &bare), None);
}

#[test]
fn a_frame_not_starting_with_soi_is_skipped() {
    let bare = without_tables(BANDS_420);
    assert_eq!(decoded(small(), &bare[1..]), None);
    assert_eq!(decoded(small(), &[]), None);
    let mut junk = bare.clone();
    junk[1] = 0xD9;
    assert_eq!(decoded(small(), &junk), None);
}

#[test]
fn a_frame_larger_than_the_marker_buffer_is_skipped() {
    let bare = without_tables(BANDS_420);
    let mut decoder = Decoder::new(small(), u32::try_from(bare.len() - 1).unwrap()).unwrap();
    assert!(decoder.decode(&bare).is_none());
    let mut fits = Decoder::new(small(), u32::try_from(bare.len()).unwrap()).unwrap();
    assert!(fits.decode(&bare).is_some());
}

#[test]
fn a_failed_frame_does_not_spoil_the_next() {
    let bare = without_tables(BANDS_420);
    let mut decoder = decoder_for(small(), &bare);
    assert!(decoder.decode(&bare[..bare.len() / 2]).is_none());
    assert!(decoder.decode(&claiming(&bare, 64, 8)).is_none());
    let picture = decoder.decode(&bare).map(|p| match p.planes {
        SourcePlanes::Bgra(plane) => plane.bytes.to_vec(),
        _ => Vec::new(),
    });
    assert_eq!(picture, Some(reference(BANDS_420)));
}

#[test]
fn the_decoder_is_strict_bgra_and_limited_to_the_granted_size() {
    // The size check runs before the scan, and `decode_into` refuses an
    // output buffer smaller than the header's picture, so no frame reaches
    // a large allocation without the limits either; they stop such a
    // header at the frame header itself.
    let options = options(size(1280, 720));
    assert!(options.strict_mode());
    assert_eq!(options.jpeg_get_out_colorspace(), ColorSpace::BGRA);
    assert_eq!((options.max_width(), options.max_height()), (1280, 720));
}

// --- frames the decoder accepts without writing every pixel -----------------

/// Where `jpeg`'s entropy-coded data starts: after its scan header.
fn scan_start(jpeg: &[u8]) -> usize {
    header_segments(jpeg).last().unwrap().1
}

/// Where `jpeg`'s first restart marker is.
fn first_restart(jpeg: &[u8]) -> usize {
    (scan_start(jpeg)..jpeg.len() - 1)
        .find(|&at| jpeg[at] == 0xFF && (0xD0..=0xD7).contains(&jpeg[at + 1]))
        .unwrap()
}

/// What one decoder makes of `frame` after decoding `earlier`, and what a
/// fresh decoder makes of it: equal when no pixel of `earlier` survives.
fn after_and_fresh(size: FrameSize, earlier: &[u8], frame: &[u8]) -> [Option<Vec<u8>>; 2] {
    let bytes = |picture: Option<SourcePicture<'_>>| {
        picture.map(|picture| match picture.planes {
            SourcePlanes::Bgra(plane) => plane.bytes.to_vec(),
            _ => panic!("not BGRA"),
        })
    };
    let room = u32::try_from(earlier.len().max(frame.len()) + 64).unwrap();
    let mut reused = Decoder::new(size, room).unwrap();
    assert!(reused.decode(earlier).is_some());
    let after = bytes(reused.decode(frame));
    let mut fresh = Decoder::new(size, room).unwrap();
    [after, bytes(fresh.decode(frame))]
}

/// The 64x16 restart fixture with its first restart marker replaced by a
/// copy of its start-of-scan segment.
fn with_a_second_scan_mid_picture() -> (Vec<u8>, Vec<u8>) {
    let bare = without_tables(BANDS_422_RESTART);
    let start = scan_start(&bare);
    let (sos, ..) = *header_segments(&bare).last().unwrap();
    let restart = first_restart(&bare);
    let mut spliced = bare[..restart].to_vec();
    spliced.extend_from_slice(&bare[sos..start]);
    spliced.extend_from_slice(&bare[restart + 2..]);
    (bare, spliced)
}

#[test]
fn a_frame_with_a_second_scan_mid_picture_leaves_no_old_pixels() {
    // Rejecting the frame and accepting it with the unwritten rows zero
    // are both good outcomes; neither may show the earlier frame.
    let (bare, spliced) = with_a_second_scan_mid_picture();
    let [after, fresh] = after_and_fresh(small(), &bare, &spliced);
    assert_eq!(after, fresh);
    if let Some(pixels) = after {
        // The second MCU row (rows 8 to 15) was never written.
        assert!(pixels[64 * 8 * 4..].iter().all(|&byte| byte == 0));
    }
}

#[test]
fn the_picture_buffer_is_cleared_before_every_decode() {
    // `zune-jpeg` 0.5.15 ends a baseline decode with `Ok` at a second
    // start-of-scan when every component was in the first, leaving the
    // rows below it unwritten, so this frame is accepted today. If an
    // upgrade rejects it, this test no longer reaches the clear: delete it
    // (the test above still holds).
    let (bare, spliced) = with_a_second_scan_mid_picture();
    let [after, _] = after_and_fresh(small(), &bare, &spliced);
    let pixels = after.expect("the spliced frame is accepted");
    assert!(pixels[64 * 8 * 4..].iter().all(|&byte| byte == 0));
}

#[test]
fn a_frame_ending_in_a_comment_mid_scan_leaves_no_old_pixels() {
    // A few MCU rows of data, then a comment segment and the end marker.
    // Rejecting it and accepting it with the rows below zero are both good
    // outcomes; neither may show the earlier frame.
    let bare = without_tables(BANDS_720P);
    let start = scan_start(&bare);
    let mut short = bare[..start + (bare.len() - start) / 10].to_vec();
    short.extend_from_slice(&[0xFF, 0xFE, 0x00, 0x02, 0xFF, 0xD9]);
    let [after, fresh] = after_and_fresh(hd(), &bare, &short);
    assert_eq!(after, fresh);
    if let Some(pixels) = after {
        let last_row = &pixels[1280 * 719 * 4..];
        assert!(last_row.iter().all(|&byte| byte == 0));
    }
}

#[test]
fn a_cut_frame_closed_by_an_end_marker_is_accepted() {
    // Strict mode stops only on reading past the data; an end marker after
    // a cut makes the decoder read zero bits for the rest, so the frame is
    // accepted with its missing part decoded from that padding, every row
    // written (the clear before the decode is pinned by the tests above).
    let eoi = [0xFF, 0xD9];
    let closed = |jpeg: &[u8], cut: usize| [&jpeg[..cut], &eoi[..]].concat();
    let bare = without_tables(BANDS_720P);
    let start = scan_start(&bare);
    let restart = without_tables(BANDS_422_RESTART);
    let cases = [
        (
            hd(),
            bare.clone(),
            closed(&bare, start + (bare.len() - start) / 2),
        ),
        (hd(), bare.clone(), closed(&bare, start)),
        (
            small(),
            restart.clone(),
            closed(&restart, first_restart(&restart)),
        ),
    ];
    for (case, (at, earlier, frame)) in cases.into_iter().enumerate() {
        let [after, fresh] = after_and_fresh(at, &earlier, &frame);
        assert!(
            after.is_some(),
            "case {case}: a closed cut frame is accepted"
        );
        assert!(after == fresh, "case {case}: pixels of the earlier frame");
    }
}
