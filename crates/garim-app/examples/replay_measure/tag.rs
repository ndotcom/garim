// SPDX-License-Identifier: GPL-3.0-or-later
//! The frame tag: the clip's frame index written into the first three
//! pixels of each delivered frame, so a sent frame says which capture
//! frame's picture it shows.
//!
//! Three pixels, not one: a region drawn over the corner, or a blur, would
//! make one check byte read as a wrong index about once in 256. The middle
//! pixel is written bit-inverted, so a smooth (blurred or filled) corner
//! cannot match all three.

use garim_core::{FaceLostSetting, PolicyOutput};

/// The bytes the tag takes at the start of row 0: three BGRA pixels.
pub(crate) const CORNER: usize = 12;

/// The green byte of the outer pixels; the middle pixel carries its
/// inverse.
const MARK: u8 = 0xA7;

/// The three pixels that carry `index`, in BGRA order.
fn pixels(index: u16) -> [u8; CORNER] {
    let [lo, hi] = index.to_le_bytes();
    let outer = [lo, MARK, hi, 0xFF];
    let middle = [!lo, !MARK, !hi, 0xFF];
    let mut corner = [0; CORNER];
    corner[..4].copy_from_slice(&outer);
    corner[4..8].copy_from_slice(&middle);
    corner[8..].copy_from_slice(&outer);
    corner
}

/// Writes `index` into the first three pixels of `row0`, a frame's first
/// row; a row shorter than three pixels is left as it is.
pub(crate) fn write(row0: &mut [u8], index: u16) {
    if let Some(corner) = row0.get_mut(..CORNER) {
        corner.copy_from_slice(&pixels(index));
    }
}

/// The index the first three pixels of `row0` carry, if all three hold
/// their pattern and agree.
pub(crate) fn read(row0: &[u8]) -> Option<u16> {
    let corner = row0.get(..CORNER)?;
    let index = u16::from_le_bytes([corner[0], corner[2]]);
    (corner == pixels(index)).then_some(index)
}

/// Whether the three pixels are the same: a held frame that fell back to
/// the solid fill (a real tag never is, its middle pixel is inverted).
pub(crate) fn uniform_corner(row0: &[u8]) -> bool {
    row0.get(..CORNER)
        .is_some_and(|corner| corner[..4] == corner[4..8] && corner[..4] == corner[8..])
}

/// Whether a frame sent under `policy` shows a capture frame's own pixels
/// at the corner, so its tag can be read. A whole-frame blur averages the
/// tag into its neighbours and could read as one by chance; a whole-frame
/// cover and the neutral frame hold no camera pixel.
pub(crate) fn keeps_tag(policy: PolicyOutput) -> bool {
    match policy {
        PolicyOutput::Covered | PolicyOutput::Holding | PolicyOutput::NoPerson => true,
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

    #[test]
    fn a_tag_round_trips() {
        for index in [0, 1, 0x00FF, 0x0100, 0xA758, u16::MAX] {
            let mut row = [0u8; 16];
            write(&mut row, index);
            assert_eq!(read(&row), Some(index), "{index}");
        }
    }

    #[test]
    fn a_uniform_corner_matching_the_outer_pixels_is_not_a_tag() {
        let mut row = [0u8; CORNER];
        write(&mut row, 300);
        let outer = [row[0], row[1], row[2], row[3]];
        let uniform: Vec<u8> = outer.iter().copied().cycle().take(CORNER).collect();
        assert_eq!(read(&uniform), None);
        assert!(uniform_corner(&uniform));
        assert!(!uniform_corner(&row));
    }

    #[test]
    fn a_wiped_pixel_is_not_a_tag() {
        for pixel in 0..3 {
            let mut row = [0u8; CORNER];
            write(&mut row, 1234);
            row[pixel * 4] ^= 0x01;
            assert_eq!(read(&row), None, "pixel {pixel}");
        }
        assert_eq!(read(&[0u8; 8]), None);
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
