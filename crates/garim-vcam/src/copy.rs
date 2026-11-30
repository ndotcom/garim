// SPDX-License-Identifier: GPL-3.0-or-later
//! Copying a composed picture into driver memory whose rows may be longer
//! than the picture's.
//!
//! Invariant: every byte of the destination is written, the bytes past
//! each picture row with zero, so nothing an earlier frame, the pool or the
//! kernel left there reaches a reader; on mismatched geometry nothing is
//! written at all.

/// Copies `src`, rows of `row` bytes packed with no padding, into `dst`,
/// rows of `stride` bytes, and zeroes the `stride - row` bytes after each
/// row. Returns `false`, writing nothing, unless `row` is not zero,
/// `stride >= row`, `src` is whole rows and `dst` is exactly as many rows
/// of `stride`.
///
/// Public only for the benchmark, which reaches it through `fake`.
#[cfg_attr(
    not(any(test, feature = "fake", target_os = "macos")),
    expect(dead_code, reason = "only the macOS transport copies rows")
)]
pub fn copy_rows(src: &[u8], row: usize, dst: &mut [u8], stride: usize) -> bool {
    if row == 0 || stride < row || !src.len().is_multiple_of(row) {
        return false;
    }
    let rows = src.len() / row;
    if rows.checked_mul(stride) != Some(dst.len()) {
        return false;
    }
    for (from, to) in src.chunks_exact(row).zip(dst.chunks_exact_mut(stride)) {
        let (picture, padding) = to.split_at_mut(row);
        picture.copy_from_slice(from);
        padding.fill(0);
    }
    true
}

/// Whether `rows` rows of `stride` bytes lie within `data_size` bytes: the
/// check before driver memory is viewed as one slice. An overflowing
/// product does not fit.
#[cfg_attr(
    not(any(test, target_os = "macos")),
    expect(dead_code, reason = "only the macOS transport views driver memory")
)]
pub(crate) fn region_fits(stride: usize, rows: usize, data_size: usize) -> bool {
    stride.checked_mul(rows).is_some_and(|len| len <= data_size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_fits_exactly_or_with_data_to_spare() {
        assert!(region_fits(5120, 720, 5120 * 720));
        assert!(region_fits(5120, 720, 5120 * 720 + 4096));
    }

    #[test]
    fn a_region_one_byte_short_does_not_fit() {
        assert!(!region_fits(5120, 720, 5120 * 720 - 1));
        assert!(!region_fits(5124, 720, 5120 * 720));
    }

    #[test]
    fn an_overflowing_region_does_not_fit() {
        assert!(!region_fits(usize::MAX, 720, usize::MAX));
        assert!(!region_fits(usize::MAX / 719, 720, usize::MAX));
    }

    const ROW: usize = 5120;
    const ROWS: usize = 6;

    fn picture() -> Vec<u8> {
        (0..ROW * ROWS).map(|i| (i % 251) as u8 + 1).collect()
    }

    #[test]
    fn rows_are_copied_and_padding_zeroed() {
        let (src, stride) = (picture(), ROW + 4);
        let mut dst = vec![0xAA; stride * ROWS];
        assert!(copy_rows(&src, ROW, &mut dst, stride));
        for (i, byte) in dst.iter().enumerate() {
            let (y, x) = (i / stride, i % stride);
            let expected = if x < ROW { src[y * ROW + x] } else { 0 };
            assert_eq!(*byte, expected, "row {y} column {x}");
        }
    }

    #[test]
    fn an_unpadded_destination_is_an_exact_copy() {
        let src = picture();
        let mut dst = vec![0xAA; src.len()];
        assert!(copy_rows(&src, ROW, &mut dst, ROW));
        assert_eq!(dst, src);
    }

    #[test]
    fn mismatched_geometry_writes_nothing() {
        let src = picture();
        let cases = [
            (ROW, ROW - 1, (ROW - 1) * ROWS),
            (ROW, ROW + 4, (ROW + 4) * ROWS - 1),
            (ROW, ROW + 4, (ROW + 4) * (ROWS + 1)),
            (ROW + 1, ROW + 4, (ROW + 4) * ROWS),
            (0, ROW, ROW * ROWS),
        ];
        for (row, stride, len) in cases {
            let mut dst = vec![0xAA; len];
            assert!(
                !copy_rows(&src, row, &mut dst, stride),
                "{row} {stride} {len}"
            );
            assert!(dst.iter().all(|&b| b == 0xAA));
        }
    }
}
