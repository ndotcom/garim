// SPDX-License-Identifier: GPL-3.0-or-later
//! The person matte the background effect composites under (ADR-0028), and
//! the bound on how old a matte may be for the frame it is used with.
//!
//! Invariants: a matte is usable only once it is stamped, and writing its
//! planes clears the stamp first, so a half-written matte is never used; it
//! is used for a frame only within [`MATTE_AGE_BOUND`] of the same capture
//! generation. The planes are derived from a camera picture (its outline and
//! its brightness); they live in memory only and are never logged, written
//! or compared ([`Matte`]'s `Debug` prints its size and stamp, never them).

use std::fmt;

use crate::frame::FrameStamp;

/// How many frames of the capture sequence a matte may lag the frame it is
/// used for (ADR-0028): a matte is used for a frame only if it was run on
/// that frame or on one at most this many earlier, of the same capture
/// generation. A later frame gets no matte rather than an outline of where
/// the person was.
pub const MATTE_AGE_BOUND: u64 = 1;

/// A person matte at the model's resolution, as the two coefficient planes
/// of a guided filter (ADR-0028): for a picture pixel of grey `y` (0..=1) at
/// a matte position, the person's weight before the compositor's edge curve
/// is `slope * y + offset` (0 background, 1 person). `plain` is the weight
/// with no picture in it (what a flat picture gives), used where the
/// picture shown is not the camera's. Each plane holds one f32 per matte
/// pixel, rows tightly packed. Stamped with the frame it was run on, if it
/// is complete. Its size is the model's, not the frame's: the compositor
/// scales it and checks its size where it uses it. The planes are derived
/// from that frame's picture: they are zeroed with the matte and never
/// logged, written or compared.
pub struct Matte {
    width: usize,
    height: usize,
    stamp: Option<FrameStamp>,
    slope: Box<[f32]>,
    offset: Box<[f32]>,
    plain: Box<[f32]>,
}

impl Matte {
    /// An empty, unstamped matte of `width` x `height`, all background (the
    /// three planes zero). The only allocations of this type; a holder makes
    /// one and reuses it.
    ///
    /// `None` when a side is zero or a plane's length in bytes cannot be
    /// addressed (`width * height * 4` overflows or exceeds `isize::MAX`).
    /// A size the system cannot allocate aborts, as every allocation does.
    pub fn new(width: usize, height: usize) -> Option<Matte> {
        let len = width.checked_mul(height)?;
        if len == 0 || len.checked_mul(size_of::<f32>())? > isize::MAX as usize {
            return None;
        }
        let zero = || vec![0.0; len].into_boxed_slice();
        Some(Matte {
            width,
            height,
            stamp: None,
            slope: zero(),
            offset: zero(),
            plain: zero(),
        })
    }

    /// Weights per row.
    pub fn width(&self) -> usize {
        self.width
    }

    /// Rows.
    pub fn height(&self) -> usize {
        self.height
    }

    /// The stamp of the frame this matte was run on; `None` while it is
    /// unstamped (new, cleared, being written, or a failed copy).
    pub fn stamp(&self) -> Option<FrameStamp> {
        self.stamp
    }

    /// The slope plane, `width * height` values row by row: how much the
    /// picture's grey moves the weight. Like the other planes it means
    /// nothing while the matte is unstamped (being written, or left
    /// half-written); a cover gets a matte only through
    /// `CoverInput::matte`, which hands out only stamped mattes within the
    /// bound.
    pub fn slope(&self) -> &[f32] {
        &self.slope
    }

    /// The offset plane, `width * height` values row by row: the weight at
    /// a grey of 0.
    pub fn offset(&self) -> &[f32] {
        &self.offset
    }

    /// The plain plane, `width * height` values row by row: the weight with
    /// no picture in it, for a person drawn from another picture than the
    /// camera's.
    pub fn plain(&self) -> &[f32] {
        &self.plain
    }

    /// The three planes to write, as (slope, offset, plain). Clears the
    /// stamp first, so the matte is not usable until [`Matte::commit`]
    /// stamps it after the write: a write that stops half-way (an error, a
    /// panic, a refusal) leaves no usable matte.
    pub fn planes_mut(&mut self) -> (&mut [f32], &mut [f32], &mut [f32]) {
        self.stamp = None;
        (&mut self.slope, &mut self.offset, &mut self.plain)
    }

    /// Stamps the matte as run on the frame of `stamp`, after its planes
    /// were written.
    pub fn commit(&mut self, stamp: FrameStamp) {
        self.stamp = Some(stamp);
    }

    /// Copies `other`'s three planes and stamp into this matte, allocating
    /// nothing. False, and this matte cleared, when the sizes differ.
    pub fn copy_from(&mut self, other: &Matte) -> bool {
        if (self.width, self.height) != (other.width, other.height) {
            self.clear();
            return false;
        }
        self.slope.copy_from_slice(&other.slope);
        self.offset.copy_from_slice(&other.offset);
        self.plain.copy_from_slice(&other.plain);
        self.stamp = other.stamp;
        true
    }

    /// Unstamps the matte and fills the three planes with zero (all
    /// background), so nothing of an earlier picture stays in it.
    pub fn clear(&mut self) {
        self.stamp = None;
        self.slope.fill(0.0);
        self.offset.fill(0.0);
        self.plain.fill(0.0);
    }

    /// Whether this matte may be used for the frame of `frame`: it is
    /// stamped, of the same capture generation, run on that frame or on one
    /// at most [`MATTE_AGE_BOUND`] earlier, never on a later one. Its size is
    /// not checked here: the compositor checks it where it scales it.
    pub fn usable_for(&self, frame: FrameStamp) -> bool {
        self.stamp.is_some_and(|matte| {
            matte.generation() == frame.generation()
                && frame
                    .sequence()
                    .checked_sub(matte.sequence())
                    .is_some_and(|age| age <= MATTE_AGE_BOUND)
        })
    }
}

/// Prints the size and the stamp, never a plane.
impl fmt::Debug for Matte {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Matte")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("stamp", &self.stamp)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{CaptureTime, FrameBuffer, FrameSize, PixelFormat};
    use crate::test_support::fixed_generation;
    use proptest::prelude::*;
    use std::time::Duration;

    /// The stamp of frame `sequence` of generation `generation`, 2 x 2 BGRA,
    /// captured `sequence` thirtieths of a second in.
    fn stamp(generation: u64, sequence: u64) -> FrameStamp {
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
        let time = CaptureTime::from_duration(Duration::from_millis(sequence.saturating_mul(33)));
        buffer
            .frame(fixed_generation(generation), sequence, time)
            .stamp()
    }

    /// A matte of 4 x 3 whose three planes hold different values (slope
    /// 0.25, offset 0.5, plain 0.75), stamped as run on that frame.
    fn matte_of(generation: u64, sequence: u64) -> Matte {
        let mut matte = Matte::new(4, 3).unwrap();
        let (slope, offset, plain) = matte.planes_mut();
        slope.fill(0.25);
        offset.fill(0.5);
        plain.fill(0.75);
        matte.commit(stamp(generation, sequence));
        matte
    }

    fn all(plane: &[f32], value: f32) -> bool {
        plane.iter().all(|&v| v == value)
    }

    #[test]
    fn matte_new_refuses_zero_or_overflowing_size() {
        assert!(Matte::new(0, 5).is_none());
        assert!(Matte::new(5, 0).is_none());
        assert!(Matte::new(usize::MAX, 2).is_none());
        assert!(Matte::new(1, isize::MAX as usize + 1).is_none());
    }

    #[test]
    fn a_new_matte_has_three_zero_planes_and_no_stamp() {
        let matte = Matte::new(256, 144).unwrap();
        assert_eq!((matte.width(), matte.height()), (256, 144));
        for plane in [matte.slope(), matte.offset(), matte.plain()] {
            assert_eq!(plane.len(), 256 * 144);
            assert!(all(plane, 0.0));
        }
        assert_eq!(matte.stamp(), None);
    }

    #[test]
    fn a_matte_of_this_frame_is_usable() {
        assert!(matte_of(1, 7).usable_for(stamp(1, 7)));
    }

    /// ADR-0028: one frame behind is the most a matte may lag.
    #[test]
    fn a_matte_older_than_the_bound_is_absent() {
        let matte = matte_of(1, 7);
        assert!(matte.usable_for(stamp(1, 7 + MATTE_AGE_BOUND)));
        assert!(!matte.usable_for(stamp(1, 8 + MATTE_AGE_BOUND)));
        assert!(!matte.usable_for(stamp(1, u64::MAX)));
        // The same without the constant, so a change of its value fails here.
        assert!(matte.usable_for(stamp(1, 7)));
        assert!(matte.usable_for(stamp(1, 8)));
        assert!(!matte.usable_for(stamp(1, 9)));
    }

    /// The bound's value is decided in ADR-0028 (item 3): one frame. A larger
    /// one is the maintainer's to decide, not a tuning knob.
    #[test]
    fn the_bound_is_one_frame() {
        assert_eq!(MATTE_AGE_BOUND, 1);
    }

    /// A matte of another capture generation is not used, whatever its
    /// sequence. Its size is not this function's to check: a matte of
    /// other dimensions is still usable by its stamp, and the compositor
    /// refuses it where it scales it.
    #[test]
    fn a_matte_of_another_generation_is_absent_whatever_its_size() {
        let matte = matte_of(1, 7);
        assert!(!matte.usable_for(stamp(2, 7)));
        assert!(!matte.usable_for(stamp(2, 8)));
        let mut other_size = Matte::new(9, 9).unwrap();
        other_size.commit(stamp(1, 7));
        assert!(other_size.usable_for(stamp(1, 7)));
    }

    #[test]
    fn a_matte_from_a_later_frame_is_absent() {
        let matte = matte_of(1, 7);
        assert!(!matte.usable_for(stamp(1, 6)));
        assert!(!matte_of(1, u64::MAX).usable_for(stamp(1, 0)));
    }

    #[test]
    fn an_uncommitted_matte_is_absent() {
        assert!(!Matte::new(4, 3).unwrap().usable_for(stamp(1, 0)));
        let mut cleared = matte_of(1, 7);
        cleared.clear();
        assert_eq!(cleared.stamp(), None);
        assert!(!cleared.usable_for(stamp(1, 7)));
    }

    #[test]
    fn clear_zeroes_the_three_planes() {
        let mut matte = matte_of(1, 7);
        matte.clear();
        assert_eq!(matte.stamp(), None);
        assert!(all(matte.slope(), 0.0));
        assert!(all(matte.offset(), 0.0));
        assert!(all(matte.plain(), 0.0));
    }

    #[test]
    fn planes_mut_clears_the_stamp() {
        let mut matte = matte_of(1, 7);
        matte.planes_mut().2[0] = 0.125;
        assert_eq!(matte.stamp(), None);
        assert!(!matte.usable_for(stamp(1, 7)));
        matte.commit(stamp(1, 8));
        assert_eq!(matte.stamp(), Some(stamp(1, 8)));
        assert_eq!(matte.plain()[..2], [0.125, 0.75]);
        assert_eq!(matte.slope()[0], 0.25);
        assert_eq!(matte.offset()[0], 0.5);
    }

    #[test]
    fn copy_from_copies_the_three_planes_and_the_stamp_and_refuses_another_size() {
        let source = matte_of(1, 7);
        let mut copy = Matte::new(4, 3).unwrap();
        assert!(copy.copy_from(&source));
        assert_eq!(copy.stamp(), source.stamp());
        assert!(all(copy.slope(), 0.25));
        assert!(all(copy.offset(), 0.5));
        assert!(all(copy.plain(), 0.75));
        let mut other = Matte::new(3, 4).unwrap();
        other.planes_mut().1.fill(0.5);
        other.commit(stamp(1, 7));
        assert!(!other.copy_from(&source));
        assert_eq!(other.stamp(), None);
        assert!(all(other.offset(), 0.0), "a refused copy clears the matte");
    }

    #[test]
    fn debug_prints_no_weight() {
        let text = format!("{:?}", matte_of(1, 7));
        assert!(text.contains("width: 4") && text.contains("stamp: Some"));
        assert!(!text.contains("0.25") && !text.contains("0.75"), "{text}");
    }

    proptest! {
        #[test]
        fn matte_usable_iff_same_generation_and_age_within_bound(
            matte_generation in 1_u64..4, frame_generation in 1_u64..4,
            matte_sequence in 0_u64..8, frame_sequence in 0_u64..8,
        ) {
            let matte = matte_of(matte_generation, matte_sequence);
            let expected = matte_generation == frame_generation
                && frame_sequence >= matte_sequence
                && frame_sequence - matte_sequence <= MATTE_AGE_BOUND;
            prop_assert_eq!(
                matte.usable_for(stamp(frame_generation, frame_sequence)),
                expected
            );
        }
    }
}
