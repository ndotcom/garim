// SPDX-License-Identifier: GPL-3.0-or-later
//! The conversion from the working format (BGRA, 1280x720, ADR-0017) to the
//! format the Linux virtual camera fixes for the life of its device: YUYV,
//! BT.601 limited range (ADR-0022).
//!
//! Invariant: the output is written only when both buffers have exactly the
//! fixed sizes; otherwise nothing is written, so a caller never sends a
//! buffer half old, half new.

#![forbid(unsafe_code)]

/// The fixed width of Garim Camera on Linux (ADR-0022).
pub const WIDTH: usize = 1280;
/// The fixed height of Garim Camera on Linux (ADR-0022).
pub const HEIGHT: usize = 720;
/// The bytes of one YUYV frame: two bytes per pixel, no row padding.
pub const YUYV_LEN: usize = WIDTH * HEIGHT * 2;
/// The bytes of one BGRA frame of the fixed size, rows packed.
const BGRA_LEN: usize = WIDTH * HEIGHT * 4;

/// Converts `bgra` (B, G, R, A per pixel, rows packed; alpha ignored) to
/// YUYV (`Y0 U Y1 V` per pixel pair), BT.601 limited range. Returns
/// `false`, writing nothing, unless `bgra` is `WIDTH * HEIGHT * 4` bytes and
/// `yuyv` is [`YUYV_LEN`] bytes.
///
/// Public only for the benchmark, which reaches it through `fake`.
pub fn convert(bgra: &[u8], yuyv: &mut [u8]) -> bool {
    if bgra.len() != BGRA_LEN || yuyv.len() != YUYV_LEN {
        return false;
    }
    let (pairs, _) = bgra.as_chunks::<8>();
    let (outputs, _) = yuyv.as_chunks_mut::<4>();
    for (pair, output) in pairs.iter().zip(outputs) {
        *output = convert_pair(pair);
    }
    true
}

/// One pixel pair: `Y0 U Y1 V`. A row of 1280 pixels is whole pairs, so no
/// pair crosses a row.
///
/// The coefficients are libyuv's 8-bit BT.601 ones (`source/row_common.cc`
/// L559-566 at 871eb273). Every value is rounded to the nearest step: the
/// offset adds half a step before the shift (`0x1080` for Y, `0x8080` for U
/// and V), as Microsoft's published formula does ("Recommended 8-Bit YUV
/// Formats for Video Rendering", section "Converting RGB888 to YUV 4:4:4";
/// `MicrosoftDocs/win32` at e4ab8a7a). libyuv's C row function truncates
/// U and V instead (`+ 0x8000`, L562-566 there); Garim rounds on every
/// platform. The pair's chroma comes from the two pixels
/// averaged with rounding before the matrix, as libyuv's `ARGBToUVRow`
/// family does with `AVGB` (L568 and around L796-798 there); FFmpeg's
/// half-width chroma path sums the pair the same way
/// (`libswscale/input.c`, `rgb16_32ToUV_half_c_template`, L317-342 at
/// f45a79f6). Taking the first pixel's chroma alone would shift colour
/// edges by a pixel.
pub(crate) fn convert_pair(pair: &[u8; 8]) -> [u8; 4] {
    let [b0, g0, r0, _, b1, g1, r1, _] = pair.map(i32::from);
    let average = |a: i32, b: i32| (a + b + 1) >> 1;
    let (b, g, r) = (average(b0, b1), average(g0, g1), average(r0, r1));
    [
        to_byte(66 * r0 + 129 * g0 + 25 * b0 + 0x1080),
        to_byte(112 * b - 74 * g - 38 * r + 0x8080),
        to_byte(66 * r1 + 129 * g1 + 25 * b1 + 0x1080),
        to_byte(112 * r - 94 * g - 18 * b + 0x8080),
    ]
}

/// The sum shifted down to a byte. With 8-bit inputs every sum above lies
/// in 4224..=60324 (Y) or 4336..=61456 (U, V): the offset is added before
/// the shift, so the sum is positive and the result 16..=235 (Y) or
/// 16..=240 (U, V).
fn to_byte(sum: i32) -> u8 {
    debug_assert!((0..=0xFFFF).contains(&sum), "sum {sum}");
    (sum >> 8) as u8
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// BT.601 limited range from the standard's own coefficients (Rec. ITU-R
    /// BT.601-7, 2.5.1 to 2.5.3) in floating point, for 8-bit R', G', B'.
    fn reference(r: u8, g: u8, b: u8) -> [f64; 3] {
        let (r, g, b) = (
            f64::from(r) / 255.0,
            f64::from(g) / 255.0,
            f64::from(b) / 255.0,
        );
        let y = 0.299 * r + 0.587 * g + 0.114 * b;
        let u = (b - y) / 1.772;
        let v = (r - y) / 1.402;
        [16.0 + 219.0 * y, 128.0 + 224.0 * u, 128.0 + 224.0 * v]
    }

    /// The pair of two equal pixels `(r, g, b)`.
    fn same(r: u8, g: u8, b: u8) -> [u8; 4] {
        convert_pair(&[b, g, r, 0xFF, b, g, r, 0xFF])
    }

    fn assert_near(r: u8, g: u8, b: u8) {
        let [y0, u, y1, v] = same(r, g, b);
        let expected = reference(r, g, b);
        for (got, want, what) in [
            (y0, expected[0], "Y0"),
            (y1, expected[0], "Y1"),
            (u, expected[1], "U"),
            (v, expected[2], "V"),
        ] {
            assert!(
                (f64::from(got) - want).abs() <= 1.0 + 1e-9,
                "({r}, {g}, {b}) {what}: {got} against {want:.2}"
            );
        }
    }

    #[test]
    fn black_and_white_are_the_limited_range_ends() {
        assert_eq!(same(0, 0, 0), [16, 128, 16, 128]);
        assert_eq!(same(255, 255, 255), [235, 128, 235, 128]);
    }

    #[test]
    fn primaries_and_grey_are_within_one_of_bt601() {
        for (r, g, b) in [
            (255, 0, 0),
            (0, 255, 0),
            (0, 0, 255),
            (128, 128, 128),
            (0x80, 0x80, 0x80),
            (191, 191, 191),
        ] {
            assert_near(r, g, b);
        }
    }

    #[test]
    fn the_neutral_grey_is_y_126_u_128_v_128() {
        assert_eq!(same(0x80, 0x80, 0x80), [126, 128, 126, 128]);
    }

    #[test]
    fn a_pair_of_two_pixels_is_y0_u_y1_v() {
        // Black then white: each Y is its own pixel's, U and V the pair's.
        let [y0, u, y1, v] = convert_pair(&[0, 0, 0, 0xFF, 255, 255, 255, 0xFF]);
        assert_eq!((y0, y1), (16, 235));
        assert_eq!((u, v), (128, 128));
    }

    #[test]
    fn blue_comes_first_in_the_input() {
        // B G R A: a blue pixel has its 255 at index 0, a red one at 2.
        let [y_blue, _, y_red, _] = convert_pair(&[255, 0, 0, 0xFF, 0, 0, 255, 0xFF]);
        assert_eq!((y_blue, y_red), (41, 82));
        assert_eq!(same(0, 0, 255)[1], 240, "U of blue is high");
        assert_eq!(same(255, 0, 0)[3], 240, "V of red is high");
    }

    #[test]
    fn alpha_is_ignored() {
        let opaque = convert_pair(&[10, 20, 30, 0xFF, 40, 50, 60, 0xFF]);
        let clear = convert_pair(&[10, 20, 30, 0x00, 40, 50, 60, 0x7F]);
        assert_eq!(opaque, clear);
    }

    #[test]
    fn averages_the_pair_with_rounding() {
        // R 0 and 3: the mean rounds to 2, giving V (224 + 0x8080) >> 8 =
        // 129; truncated to 1 it would be (112 + 0x8080) >> 8 = 128.
        assert_eq!(convert_pair(&[0, 0, 0, 0xFF, 0, 0, 3, 0xFF])[3], 129);
        // Not the first pixel's chroma alone: black then red average to R
        // 128, V (112 * 128 + 0x8080) >> 8 = 184 (black alone gives 128).
        assert_eq!(convert_pair(&[0, 0, 0, 0xFF, 0, 0, 255, 0xFF])[3], 184);
    }

    proptest! {
        #[test]
        fn every_output_is_within_the_limited_range(pair in any::<[u8; 8]>()) {
            let [y0, u, y1, v] = convert_pair(&pair);
            prop_assert!((16..=235).contains(&y0));
            prop_assert!((16..=235).contains(&y1));
            prop_assert!((16..=240).contains(&u));
            prop_assert!((16..=240).contains(&v));
        }
    }

    fn frame_of(pixel: [u8; 4]) -> Vec<u8> {
        pixel.repeat(WIDTH * HEIGHT)
    }

    #[test]
    fn a_whole_frame_is_1843200_bytes_of_pairs() {
        assert_eq!(YUYV_LEN, 1_843_200);
        let bgra = frame_of([0x80, 0x80, 0x80, 0xFF]);
        let mut yuyv = vec![0xAA; YUYV_LEN];
        assert!(convert(&bgra, &mut yuyv));
        let (pairs, _) = yuyv.as_chunks::<4>();
        assert!(pairs.iter().all(|pair| *pair == [126, 128, 126, 128]));
    }

    #[test]
    fn the_last_pair_of_the_frame_is_converted() {
        let mut bgra = frame_of([0, 0, 0, 0xFF]);
        let end = bgra.len();
        bgra[end - 4..].copy_from_slice(&[255, 255, 255, 0xFF]);
        let mut yuyv = vec![0xAA; YUYV_LEN];
        assert!(convert(&bgra, &mut yuyv));
        assert_eq!(yuyv[YUYV_LEN - 4..], [16, 128, 235, 128]);
        assert_eq!(yuyv[..4], [16, 128, 16, 128]);
    }

    #[test]
    fn wrong_sizes_write_nothing() {
        let bgra = frame_of([0, 0, 0, 0xFF]);
        for (input, output) in [
            (bgra.len() - 4, YUYV_LEN),
            (bgra.len() + 4, YUYV_LEN),
            (bgra.len(), YUYV_LEN - 2),
            (bgra.len(), YUYV_LEN + 2),
            (0, 0),
        ] {
            let extended = [bgra.clone(), vec![0; 4]].concat();
            let mut yuyv = vec![0xAA; output];
            assert!(!convert(&extended[..input], &mut yuyv), "{input} {output}");
            assert!(yuyv.iter().all(|&byte| byte == 0xAA));
        }
    }
}
