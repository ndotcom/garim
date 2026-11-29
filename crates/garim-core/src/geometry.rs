// SPDX-License-Identifier: GPL-3.0-or-later
//! Integer pixel geometry in a frame's pixel space.

use std::num::NonZeroU32;

use crate::frame::FrameSize;

/// A pixel position, x to the right and y down from the top-left corner.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PixelPoint {
    /// Column.
    pub x: i32,
    /// Row.
    pub y: i32,
}

/// An axis-aligned rectangle with its top-left corner at (`x`, `y`). It holds
/// the columns `x..x + width` and the rows `y..y + height`: half-open on the
/// right and bottom, so adjacent rectangles do not overlap. The far edge may
/// lie beyond `i32::MAX`; all arithmetic on it is done in `i64`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PixelRect {
    /// Left column.
    pub x: i32,
    /// Top row.
    pub y: i32,
    /// Number of columns.
    pub width: u32,
    /// Number of rows.
    pub height: u32,
}

impl PixelRect {
    /// True when the rectangle holds no pixel.
    pub const fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// True when `point` is one of the rectangle's pixels.
    pub fn contains(self, point: PixelPoint) -> bool {
        let inside = |start: i32, len: u32, at: i32| {
            i64::from(start) <= i64::from(at) && i64::from(at) < i64::from(start) + i64::from(len)
        };
        inside(self.x, self.width, point.x) && inside(self.y, self.height, point.y)
    }

    /// The pixels both rectangles hold, or `None` when they share none.
    pub fn intersection(self, other: PixelRect) -> Option<PixelRect> {
        let (x, width) = overlap(self.x, self.width, other.x, other.width)?;
        let (y, height) = overlap(self.y, self.height, other.y, other.height)?;
        Some(PixelRect {
            x,
            y,
            width,
            height,
        })
    }

    /// The part of the rectangle inside a frame of `size`, or `None` when no
    /// pixel of it is inside.
    pub fn clamped_to(self, size: FrameSize) -> Option<PixelRect> {
        self.intersection(PixelRect {
            x: 0,
            y: 0,
            width: size.width(),
            height: size.height(),
        })
    }

    /// The rectangle scaled by `numerator / denominator` about its centre.
    /// Edges round outward, so a factor of at least one always yields a
    /// rectangle that contains the original. Never overflows: when the result
    /// would leave the representable range, it is cut to the largest
    /// rectangle that still contains the original's pixels (for a factor of at
    /// least one) and stays representable.
    pub fn scaled_about_centre(self, numerator: u32, denominator: NonZeroU32) -> PixelRect {
        let (x, width) = scale_span(self.x, self.width, numerator, denominator);
        let (y, height) = scale_span(self.y, self.height, numerator, denominator);
        PixelRect {
            x,
            y,
            width,
            height,
        }
    }
}

/// The common part of two half-open spans, or `None` when it is empty.
fn overlap(a: i32, a_len: u32, b: i32, b_len: u32) -> Option<(i32, u32)> {
    let start = a.max(b);
    let end = (i64::from(a) + i64::from(a_len)).min(i64::from(b) + i64::from(b_len));
    let len = u32::try_from(end - i64::from(start)).ok()?;
    (len > 0).then_some((start, len))
}

/// Scales one span about its centre; see [`PixelRect::scaled_about_centre`].
fn scale_span(start: i32, len: u32, numerator: u32, denominator: NonZeroU32) -> (i32, u32) {
    // Any length beyond 2^40 saturates below anyway; capping it keeps the
    // doubled coordinates far inside i64.
    let scaled = (u64::from(len) * u64::from(numerator))
        .div_ceil(u64::from(denominator.get()))
        .min(1 << 40);
    let scaled = i64::try_from(scaled).unwrap_or(1 << 40);
    let (start, len) = (i64::from(start), i64::from(len));
    // Doubled centre, so a half-pixel centre needs no rounding yet.
    let centre2 = 2 * start + len;
    let lo = (centre2 - scaled).div_euclid(2);
    let hi = (centre2 + scaled + 1).div_euclid(2);
    let max_len = i64::from(u32::MAX);
    // Every lower bound but the last is at most `start`, so the original
    // stays inside; the last only applies to a shrunk span whose centre lies
    // beyond i32::MAX, which is moved left whole rather than stretched.
    let clamped_lo = lo
        .max(i64::from(i32::MIN))
        .max(start + len - max_len)
        .min(i64::from(i32::MAX));
    let shift = (lo - clamped_lo).max(0);
    let hi = (hi - shift).min(clamped_lo + max_len);
    let x = i32::try_from(clamped_lo).unwrap_or(i32::MAX);
    let width = u32::try_from(hi - clamped_lo).unwrap_or(u32::MAX);
    (x, width)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> PixelRect {
        PixelRect {
            x,
            y,
            width,
            height,
        }
    }

    fn contains_rect(outer: PixelRect, inner: PixelRect) -> bool {
        let (ox, oy) = (i64::from(outer.x), i64::from(outer.y));
        let (ix, iy) = (i64::from(inner.x), i64::from(inner.y));
        ox <= ix
            && oy <= iy
            && ox + i64::from(outer.width) >= ix + i64::from(inner.width)
            && oy + i64::from(outer.height) >= iy + i64::from(inner.height)
    }

    fn any_rect() -> impl Strategy<Value = PixelRect> {
        (any::<i32>(), any::<i32>(), any::<u32>(), any::<u32>())
            .prop_map(|(x, y, w, h)| rect(x, y, w, h))
    }

    #[test]
    fn rect_is_half_open() {
        let r = rect(2, 3, 4, 5);
        assert!(r.contains(PixelPoint { x: 2, y: 3 }));
        assert!(r.contains(PixelPoint { x: 5, y: 7 }));
        assert!(!r.contains(PixelPoint { x: 6, y: 3 }));
        assert!(!r.contains(PixelPoint { x: 2, y: 8 }));
        assert!(!r.contains(PixelPoint { x: 1, y: 3 }));
        assert!(rect(0, 0, 0, 5).is_empty());
        assert!(!rect(0, 0, 0, 5).contains(PixelPoint { x: 0, y: 0 }));
        assert_eq!(rect(0, 0, 2, 2).intersection(rect(2, 0, 2, 2)), None);
    }

    proptest! {
        #[test]
        fn clamped_rect_lies_inside_the_frame(
            r in any_rect(), w in 1_u32..5000, h in 1_u32..5000,
        ) {
            let size = FrameSize::new(w, h).unwrap();
            if let Some(clamped) = r.clamped_to(size) {
                prop_assert!(!clamped.is_empty());
                prop_assert!(contains_rect(rect(0, 0, w, h), clamped));
                prop_assert!(contains_rect(r, clamped));
            }
        }

        #[test]
        fn scaled_rect_contains_the_original_when_the_factor_is_at_least_one(
            r in any_rect(), denominator in 1_u32..64, extra in 0_u32..256,
        ) {
            let numerator = denominator + extra;
            let scaled = r.scaled_about_centre(numerator, NonZeroU32::new(denominator).unwrap());
            prop_assert!(contains_rect(scaled, r));
        }

        #[test]
        fn intersection_is_contained_in_both(a in any_rect(), b in any_rect()) {
            if let Some(i) = a.intersection(b) {
                prop_assert!(!i.is_empty());
                prop_assert!(contains_rect(a, i));
                prop_assert!(contains_rect(b, i));
            }
        }
    }

    #[test]
    fn rect_arithmetic_saturates_at_the_integer_limits() {
        let huge = rect(i32::MAX, i32::MAX, u32::MAX, u32::MAX);
        assert!(huge.contains(PixelPoint {
            x: i32::MAX,
            y: i32::MAX
        }));
        let low = rect(i32::MIN, i32::MIN, u32::MAX, u32::MAX);
        assert_eq!(low.intersection(huge), None);
        assert_eq!(huge.intersection(huge), Some(huge));
        let one = NonZeroU32::new(1).unwrap();
        for r in [huge, low, rect(0, 0, u32::MAX, u32::MAX)] {
            let scaled = r.scaled_about_centre(u32::MAX, one);
            assert!(contains_rect(scaled, r));
            assert_eq!(scaled.width, u32::MAX);
        }
        let shrunk = huge.scaled_about_centre(0, one);
        assert!(shrunk.width <= 1 && shrunk.height <= 1);
    }
}
