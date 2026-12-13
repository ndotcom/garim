// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame tag and the compose mark: numbers written into pixels, so a
//! sent frame says which capture frame's picture it shows and which call
//! of the cover drew it.
//!
//! The tag: the clip's frame index, written into the three pixels at each
//! of the frame's four corners before it is delivered. A cover region over
//! one corner leaves the others to read; corners that read different
//! indices are not trusted at all. The mark: the cover call's number,
//! written by the example's cover wrapper after the real cover drew, into
//! pixels 3 to 5 of the first row, where no corner tag is on a frame nine
//! or more pixels wide.
//!
//! Three pixels, not one: a region drawn over a corner, or a blur, would
//! make one check byte read as a wrong index about once in 256. The middle
//! pixel is written bit-inverted, so a smooth (blurred or filled) corner
//! cannot match all three. Identity stamped into the picture is how
//! WebRTC's old `rtc_tools/barcode_tools` and Chromium's
//! `media/cast/test/utility/barcode.cc` measured a pipeline; they use
//! large, error-tolerant codes because their paths are lossy, while this
//! path is exact BGRA, so a small exact pattern suffices, and a pattern
//! that does not read is reported unknown, never guessed.

use garim_core::{FaceLostSetting, PolicyOutput};

/// The bytes one pattern takes: three BGRA pixels.
pub(crate) const PATTERN: usize = 12;

/// Where the mark starts in the first row: pixels 3 to 5.
pub(crate) const MARK_AT: usize = PATTERN;

/// The green byte of the outer pixels; the middle pixel carries its
/// inverse.
const CHECK: u8 = 0xA7;

/// The three pixels that carry `value`, in BGRA order.
fn pixels(value: u16) -> [u8; PATTERN] {
    let [lo, hi] = value.to_le_bytes();
    let outer = [lo, CHECK, hi, 0xFF];
    let middle = [!lo, !CHECK, !hi, 0xFF];
    let mut pattern = [0; PATTERN];
    pattern[..4].copy_from_slice(&outer);
    pattern[4..8].copy_from_slice(&middle);
    pattern[8..].copy_from_slice(&outer);
    pattern
}

/// Writes `value`'s pattern at `offset`; bytes too short are left as they
/// are.
fn write_at(bytes: &mut [u8], offset: usize, value: u16) {
    if let Some(slot) = bytes.get_mut(offset..offset.saturating_add(PATTERN)) {
        slot.copy_from_slice(&pixels(value));
    }
}

/// The value a pattern carries, if all three pixels hold it and agree.
fn read(pattern: &[u8; PATTERN]) -> Option<u16> {
    let value = u16::from_le_bytes([pattern[0], pattern[2]]);
    (*pattern == pixels(value)).then_some(value)
}

/// Byte offsets of the four corner tags in a frame of `width` x `height`,
/// stride 4 x width: top left, top right, bottom left, bottom right.
pub(crate) fn corners(width: usize, height: usize) -> [usize; 4] {
    let row = width * 4;
    [
        0,
        row.saturating_sub(PATTERN),
        height.saturating_sub(1) * row,
        (height * row).saturating_sub(PATTERN),
    ]
}

/// Writes `index` into the four corners of `frame`, `width` x `height`,
/// stride 4 x width.
pub(crate) fn write_tags(frame: &mut [u8], width: usize, height: usize, index: u16) {
    for offset in corners(width, height) {
        write_at(frame, offset, index);
    }
}

/// Writes `sequence` as the mark into `row0`, a frame's first row.
pub(crate) fn write_mark(row0: &mut [u8], sequence: u16) {
    write_at(row0, MARK_AT, sequence);
}

/// The mark `pattern` carries, if it reads.
pub(crate) fn read_mark(pattern: &[u8; PATTERN]) -> Option<u16> {
    read(pattern)
}

/// What the four corner patterns of one frame say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Corners {
    /// Every readable corner carries `index`; `readable` of them read.
    Index { index: u16, readable: u8 },
    /// Two readable corners carry different indices.
    Disagree,
    /// No corner reads.
    Unreadable,
}

/// The index the readable corners agree on; see [`Corners`].
pub(crate) fn read_corners(patterns: &[[u8; PATTERN]; 4]) -> Corners {
    let mut agreed: Option<(u16, u8)> = None;
    for index in patterns.iter().filter_map(read) {
        agreed = match agreed {
            None => Some((index, 1)),
            Some((seen, readable)) if seen == index => Some((seen, readable + 1)),
            Some(_) => return Corners::Disagree,
        };
    }
    agreed.map_or(Corners::Unreadable, |(index, readable)| Corners::Index {
        index,
        readable,
    })
}

/// The four corner patterns, from a frame's first and last rows (exactly
/// the row's bytes); `None` for a row shorter than one pattern.
pub(crate) fn row_patterns(first: &[u8], last: &[u8]) -> Option<[[u8; PATTERN]; 4]> {
    let ends = |row: &[u8]| Some((*row.first_chunk()?, *row.last_chunk()?));
    let (top_left, top_right) = ends(first)?;
    let (bottom_left, bottom_right) = ends(last)?;
    Some([top_left, top_right, bottom_left, bottom_right])
}

/// What the reader keeps of a sent frame's pixels: the four corner tags
/// and the mark, never the rest of the picture. Its `Debug` prints no
/// byte, so a formatted row never carries pixels of a sent frame.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tags {
    pub(crate) patterns: [[u8; PATTERN]; 4],
    pub(crate) mark: [u8; PATTERN],
}

impl std::fmt::Debug for Tags {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tags").finish_non_exhaustive()
    }
}

/// The tags of a sent frame of `width` x `height`, stride 4 x width;
/// `None` when `bytes` is not exactly that long, so a frame of another
/// layout is never read at the wrong offsets.
pub(crate) fn copy_tags(bytes: &[u8], width: usize, height: usize) -> Option<Tags> {
    let row = width.checked_mul(4)?;
    if bytes.len() != row.checked_mul(height)? || height == 0 {
        return None;
    }
    let first = bytes.get(..row)?;
    let last = bytes.get((height - 1) * row..)?;
    Some(Tags {
        patterns: row_patterns(first, last)?,
        mark: *first.get(MARK_AT..)?.first_chunk()?,
    })
}

/// Whether a frame sent under `policy` shows a capture frame's own pixels
/// at the corners, so its tag can be read. A whole-frame blur averages the
/// tag into its neighbours and could read as one by chance; a whole-frame
/// cover and the neutral frame hold no camera pixel.
pub(crate) fn keeps_tag(policy: PolicyOutput) -> bool {
    match policy {
        PolicyOutput::Covered
        | PolicyOutput::Holding
        | PolicyOutput::NoPerson
        | PolicyOutput::NotCovering => true,
        PolicyOutput::FaceNotFound(setting) => match setting {
            FaceLostSetting::ShowAsIs | FaceLostSetting::Freeze => true,
            FaceLostSetting::StrongBlur | FaceLostSetting::WholeFrameCover(_) => false,
        },
        PolicyOutput::Neutral => false,
    }
}

#[cfg(test)]
mod tests {
    use garim_core::{FaceLostSetting, PolicyOutput, WholeFrameFill};

    use super::*;

    fn tagged(index: u16) -> [u8; PATTERN] {
        pixels(index)
    }

    const SMOOTH: [u8; PATTERN] = [0x40; PATTERN];

    #[test]
    fn a_tag_round_trips() {
        for index in [0, 1, 0x00FF, 0x0100, 0xA758, u16::MAX] {
            assert_eq!(read(&tagged(index)), Some(index), "{index}");
        }
    }

    #[test]
    fn a_uniform_corner_matching_the_outer_pixels_is_not_a_tag() {
        let pattern = tagged(300);
        let mut flat = [0; PATTERN];
        for pixel in flat.chunks_mut(4) {
            pixel.copy_from_slice(&pattern[..4]);
        }
        assert_eq!(read(&flat), None);
    }

    #[test]
    fn a_wiped_pixel_is_not_a_tag() {
        for pixel in 0..3 {
            let mut pattern = tagged(1234);
            pattern[pixel * 4] ^= 0x01;
            assert_eq!(read(&pattern), None, "pixel {pixel}");
        }
    }

    #[test]
    fn the_four_corner_offsets_are_the_frames_corners() {
        let (width, height) = (6, 4);
        assert_eq!(corners(width, height), [0, 12, 72, 84]);
        let mut frame = vec![0; width * height * 4];
        write_tags(&mut frame, width, height, 513);
        let row = width * 4;
        let patterns = row_patterns(&frame[..row], &frame[(height - 1) * row..]).unwrap();
        for pattern in &patterns {
            assert_eq!(read(pattern), Some(513));
        }
        assert!(frame[row..(height - 1) * row].iter().all(|&byte| byte == 0));
    }

    #[test]
    fn corners_that_agree_give_the_index_and_their_count() {
        let all = [tagged(9); 4];
        assert_eq!(
            read_corners(&all),
            Corners::Index {
                index: 9,
                readable: 4
            }
        );
        let one = [SMOOTH, [0x11; PATTERN], tagged(9), [0x22; PATTERN]];
        assert_eq!(
            read_corners(&one),
            Corners::Index {
                index: 9,
                readable: 1
            }
        );
        let mut wiped = tagged(9);
        wiped[0] ^= 1;
        assert_eq!(read_corners(&[wiped; 4]), Corners::Unreadable);
    }

    #[test]
    fn two_corners_against_two_disagree() {
        let patterns = [tagged(4), tagged(5), tagged(4), tagged(5)];
        assert_eq!(read_corners(&patterns), Corners::Disagree);
    }

    #[test]
    fn four_uniform_corners_are_unreadable_and_three_with_one_tag_read() {
        assert_eq!(read_corners(&[SMOOTH; 4]), Corners::Unreadable);
        let three = [SMOOTH, SMOOTH, tagged(2), SMOOTH];
        assert_eq!(
            read_corners(&three),
            Corners::Index {
                index: 2,
                readable: 1
            }
        );
    }

    #[test]
    fn a_mark_round_trips_and_does_not_overlap_the_first_corner() {
        let width = 9;
        let mut row = vec![0; width * 4];
        write_tags(&mut row, width, 1, 77);
        write_mark(&mut row, 40_000);
        assert_eq!(
            read_mark(row[MARK_AT..].first_chunk().unwrap()),
            Some(40_000)
        );
        let patterns = row_patterns(&row, &row).unwrap();
        assert_eq!(read(&patterns[0]), Some(77));
        assert_eq!(read(&patterns[1]), Some(77));
    }

    #[test]
    fn the_reader_copies_four_corners_and_the_mark_from_sent_bytes() {
        let (width, height) = (10, 3);
        let mut frame = vec![0x33; width * height * 4];
        write_tags(&mut frame, width, height, 21);
        write_mark(&mut frame, 6);
        let tags = copy_tags(&frame, width, height).unwrap();
        assert_eq!(
            read_corners(&tags.patterns),
            Corners::Index {
                index: 21,
                readable: 4
            }
        );
        assert_eq!(read_mark(&tags.mark), Some(6));
        // The last row's tag is read at (h - 1) x 4w.
        frame[(height - 1) * width * 4] ^= 1;
        let tags = copy_tags(&frame, width, height).unwrap();
        assert_eq!(read(&tags.patterns[2]), None);
    }

    #[test]
    fn the_tags_debug_prints_no_byte_of_the_frame() {
        let mut frame = vec![0xC5; 10 * 3 * 4];
        write_tags(&mut frame, 10, 3, 21);
        let tags = copy_tags(&frame, 10, 3).unwrap();
        assert_eq!(format!("{tags:?}"), "Tags { .. }");
    }

    #[test]
    fn a_frame_of_another_length_is_unreadable() {
        let frame = vec![0; 10 * 3 * 4];
        assert!(copy_tags(&frame, 10, 3).is_some());
        assert_eq!(copy_tags(&frame[..frame.len() - 1], 10, 3), None);
        assert_eq!(copy_tags(&[frame.clone(), vec![0]].concat(), 10, 3), None);
        assert_eq!(copy_tags(&frame, 10, 0), None);
    }

    #[test]
    fn only_the_policies_that_keep_a_picture_keep_the_tag() {
        let lost = PolicyOutput::FaceNotFound;
        let cases = [
            (PolicyOutput::Covered, true),
            (PolicyOutput::Holding, true),
            (PolicyOutput::NoPerson, true),
            (lost(FaceLostSetting::ShowAsIs), true),
            (lost(FaceLostSetting::Freeze), true),
            (lost(FaceLostSetting::StrongBlur), false),
            (
                lost(FaceLostSetting::WholeFrameCover(WholeFrameFill::Solid)),
                false,
            ),
            (
                lost(FaceLostSetting::WholeFrameCover(WholeFrameFill::Image)),
                false,
            ),
            (PolicyOutput::Neutral, false),
        ];
        for (policy, keeps) in cases {
            assert_eq!(keeps_tag(policy), keeps, "{policy:?}");
        }
    }
}
