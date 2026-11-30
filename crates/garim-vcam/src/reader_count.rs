// SPDX-License-Identifier: GPL-3.0-or-later
//! Decoding the reader count the macOS camera extension publishes as its
//! `gclc` device property: the decimal text of the number of clients
//! reading its source stream (`String(count)` in the extension).
//!
//! Invariant: anything that is not such a number is
//! [`ReaderCount::Unknown`], never zero, so a malformed value cannot make
//! the host believe nobody reads the camera.

use crate::camera::ReaderCount;

/// The most digits a `u32` has.
const MAX_DIGITS: usize = 10;

/// `Known(n)` only for the canonical decimal text of `n`, the one form the
/// extension writes: a single `"0"`, or 1 to 10 ASCII digits whose first is
/// not `0` and whose value fits a `u32`. Leading zeros, signs, spaces,
/// non-ASCII digits, an empty input and overflow are `Unknown`.
#[cfg_attr(
    not(any(test, target_os = "macos")),
    expect(dead_code, reason = "only the macOS transport reads the count")
)]
pub(crate) fn decode_reader_count(bytes: &[u8]) -> ReaderCount {
    if bytes.is_empty() || bytes.len() > MAX_DIGITS || !bytes.iter().all(u8::is_ascii_digit) {
        return ReaderCount::Unknown;
    }
    if bytes.len() > 1 && bytes[0] == b'0' {
        return ReaderCount::Unknown;
    }
    let value = bytes
        .iter()
        .fold(0_u64, |value, digit| value * 10 + u64::from(digit - b'0'));
    u32::try_from(value).map_or(ReaderCount::Unknown, ReaderCount::Known)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn reader_count_decodes_plain_decimal() {
        assert_eq!(decode_reader_count(b"0"), ReaderCount::Known(0));
        assert_eq!(decode_reader_count(b"1"), ReaderCount::Known(1));
        assert_eq!(decode_reader_count(b"42"), ReaderCount::Known(42));
        assert_eq!(
            decode_reader_count(b"4294967295"),
            ReaderCount::Known(u32::MAX)
        );
    }

    #[test]
    fn reader_count_rejects_sign_space_empty_leading_zeros_non_ascii_digits_and_overflow() {
        let malformed: [&[u8]; 13] = [
            b"+1",
            b"-1",
            b" 1",
            b"1 ",
            b"",
            "١".as_bytes(),
            b"0x1",
            b"4294967296",
            b"00000000001",
            b"99999999999",
            b"00",
            b"01",
            b"007",
        ];
        for bytes in malformed {
            assert_eq!(
                decode_reader_count(bytes),
                ReaderCount::Unknown,
                "{bytes:?}"
            );
        }
    }

    proptest! {
        #[test]
        fn reader_count_round_trips_every_u32(n in any::<u32>()) {
            prop_assert_eq!(decode_reader_count(n.to_string().as_bytes()), ReaderCount::Known(n));
        }

        #[test]
        fn arbitrary_bytes_are_known_only_for_canonical_digits(
            bytes in proptest::collection::vec(any::<u8>(), 0..16)
        ) {
            if let ReaderCount::Known(n) = decode_reader_count(&bytes) {
                prop_assert_eq!(bytes, n.to_string().into_bytes());
            }
        }

        #[test]
        fn digit_strings_are_known_exactly_when_canonical(text in "[0-9]{1,12}") {
            let canonical = text.parse::<u32>().ok().filter(|n| n.to_string() == text);
            let expected = canonical.map_or(ReaderCount::Unknown, ReaderCount::Known);
            prop_assert_eq!(decode_reader_count(text.as_bytes()), expected);
        }
    }
}
