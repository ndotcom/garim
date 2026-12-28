// SPDX-License-Identifier: GPL-3.0-or-later
//! The person matte the background effect composites under (ADR-0028), and
//! the rule for how old a matte may be for the frame it is used with.
//!
//! Invariants: a matte is usable only once it is stamped, and writing its
//! weights clears the stamp first, so a half-written matte is never used; it
//! is used for a frame only under [`Matte::usable_for`]'s rule, of the same
//! capture generation and never a later frame's. The weights live in memory
//! only and are never logged, written or compared ([`Matte`]'s `Debug`
//! prints its size and stamp, never them).

use std::fmt;
use std::time::Duration;

use crate::frame::FrameStamp;

/// How many frames of the capture sequence (frames handed over: a picture
/// dropped before the hand-over has no number) a matte may lag the frame it
/// is used for whatever their capture times (ADR-0028, §3): a matte run on
/// the frame before is always usable, as on a slow feed it is the newest
/// there is. The first clause of [`Matte::usable_for`].
pub const MATTE_FRAME_BEFORE: u64 = 1;

/// The capture time an older matte must be younger than (strictly) to be
/// used for a frame further back than [`MATTE_FRAME_BEFORE`] (ADR-0028,
/// amendment of 2026-12-20). The second clause of [`Matte::usable_for`].
pub const MATTE_AGE_TIME: Duration = Duration::from_millis(200);

/// How many frames of the capture sequence (frames handed over: a picture
/// dropped before the hand-over has no number) the second clause of
/// [`Matte::usable_for`] reaches back at most (ADR-0028, amendment of
/// 2026-12-20): [`MATTE_AGE_TIME`] at 30 fps. Capture times are arrival
/// times, so frames that arrive in a burst, or repeat a stamp, could make an
/// old matte look young; the cap bounds that by the sequence.
pub const MATTE_AGE_CAP_FRAMES: u64 = 6;

/// A person matte: one weight per matte pixel, rows tightly packed, 0 for
/// background and 255 for the person; and the stamp of the frame it was run
/// on, if it is complete. Its size is the model's, not the frame's: the
/// compositor scales it and checks its size where it uses it.
pub struct Matte {
    width: usize,
    height: usize,
    stamp: Option<FrameStamp>,
    alpha: Box<[u8]>,
}

impl Matte {
    /// An empty, unstamped matte of `width` x `height`, all background. The
    /// only allocation of this type; a holder makes one and reuses it.
    ///
    /// `None` when a side is zero or the number of weights cannot be
    /// addressed (`width * height` overflows or exceeds `isize::MAX`). A
    /// size the system cannot allocate aborts, as every allocation does.
    pub fn new(width: usize, height: usize) -> Option<Matte> {
        let len = width.checked_mul(height)?;
        if len == 0 || len > isize::MAX as usize {
            return None;
        }
        Some(Matte {
            width,
            height,
            stamp: None,
            alpha: vec![0; len].into_boxed_slice(),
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

    /// The weights, `width * height` of them, row by row. They mean nothing
    /// while the matte is unstamped (being written, or left half-written);
    /// a cover gets a matte only through `CoverInput::matte`, which hands
    /// out only stamped mattes [`Matte::usable_for`] the frame.
    pub fn alpha(&self) -> &[u8] {
        &self.alpha
    }

    /// The weights to write. Clears the stamp first, so the matte is not
    /// usable until [`Matte::commit`] stamps it after the write: a write
    /// that stops half-way (an error, a panic) leaves no usable matte.
    pub fn alpha_mut(&mut self) -> &mut [u8] {
        self.stamp = None;
        &mut self.alpha
    }

    /// Stamps the matte as run on the frame of `stamp`, after its weights
    /// were written.
    pub fn commit(&mut self, stamp: FrameStamp) {
        self.stamp = Some(stamp);
    }

    /// Copies `other`'s weights and stamp into this matte, allocating
    /// nothing. False, and this matte cleared, when the sizes differ.
    pub fn copy_from(&mut self, other: &Matte) -> bool {
        if (self.width, self.height) != (other.width, other.height) {
            self.clear();
            return false;
        }
        self.alpha.copy_from_slice(&other.alpha);
        self.stamp = other.stamp;
        true
    }

    /// Unstamps the matte and sets every weight to background, so nothing of
    /// an earlier picture's outline stays in it.
    pub fn clear(&mut self) {
        self.stamp = None;
        self.alpha.fill(0);
    }

    /// Whether this matte may be used for the frame of `frame`: it is
    /// stamped, of the same capture generation, run on that frame or an
    /// earlier one (never a later one), and either at most
    /// [`MATTE_FRAME_BEFORE`] frames earlier, or captured less than
    /// [`MATTE_AGE_TIME`] before it and at most [`MATTE_AGE_CAP_FRAMES`]
    /// frames earlier. A frame captured before the matte (time gone back)
    /// meets only the first clause. Its size is not checked here: the
    /// compositor checks it where it scales it.
    ///
    /// Each matte is judged alone: with time gone back an older matte can
    /// be usable while a newer one is not, which a monotonic capture clock
    /// does not produce.
    pub fn usable_for(&self, frame: FrameStamp) -> bool {
        self.stamp.is_some_and(|matte| {
            matte.generation() == frame.generation() && within_age(matte, frame)
        })
    }
}

/// The age part of [`Matte::usable_for`]'s rule, for a matte and a frame of
/// one generation.
fn within_age(matte: FrameStamp, frame: FrameStamp) -> bool {
    let Some(frames) = frame.sequence().checked_sub(matte.sequence()) else {
        return false;
    };
    let young = || {
        frame
            .time()
            .checked_duration_since(matte.time())
            .is_some_and(|age| age < MATTE_AGE_TIME)
    };
    frames <= MATTE_FRAME_BEFORE || (frames <= MATTE_AGE_CAP_FRAMES && young())
}

/// Prints the size and the stamp, never a weight.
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
    /// captured `millis` milliseconds in.
    fn stamp_at(generation: u64, sequence: u64, millis: u64) -> FrameStamp {
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
        let time = CaptureTime::from_duration(Duration::from_millis(millis));
        buffer
            .frame(fixed_generation(generation), sequence, time)
            .stamp()
    }

    /// The stamp of frame `sequence` of generation `generation`, captured
    /// `sequence` × 33 ms in.
    fn stamp(generation: u64, sequence: u64) -> FrameStamp {
        stamp_at(generation, sequence, sequence.saturating_mul(33))
    }

    fn matte_of(generation: u64, sequence: u64) -> Matte {
        matte_at(stamp(generation, sequence))
    }

    fn matte_at(stamp: FrameStamp) -> Matte {
        let mut matte = Matte::new(4, 3).unwrap();
        matte.alpha_mut().fill(200);
        matte.commit(stamp);
        matte
    }

    /// The matte of frame 10 captured at 1000 ms, and whether it is usable
    /// for frame `10 + d` captured `millis` after it.
    fn usable_after(d: u64, millis: u64) -> bool {
        matte_at(stamp_at(1, 10, 1000)).usable_for(stamp_at(1, 10 + d, 1000 + millis))
    }

    #[test]
    fn matte_new_refuses_zero_or_overflowing_size() {
        assert!(Matte::new(0, 5).is_none());
        assert!(Matte::new(5, 0).is_none());
        assert!(Matte::new(usize::MAX, 2).is_none());
        assert!(Matte::new(1, isize::MAX as usize + 1).is_none());
        let matte = Matte::new(256, 144).unwrap();
        assert_eq!((matte.width(), matte.height()), (256, 144));
        assert_eq!(matte.alpha().len(), 256 * 144);
        assert!(matte.alpha().iter().all(|&a| a == 0));
        assert_eq!(matte.stamp(), None);
    }

    #[test]
    fn a_matte_of_this_frame_is_usable() {
        assert!(matte_of(1, 7).usable_for(stamp(1, 7)));
    }

    #[test]
    fn the_frame_before_is_usable_whatever_the_time() {
        for millis in [33, 250, 600] {
            assert!(usable_after(1, millis), "{millis}");
        }
    }

    #[test]
    fn an_older_matte_is_usable_under_two_hundred_milliseconds_and_six_frames() {
        for d in 2..=6 {
            assert!(usable_after(d, 33 * d), "{d}");
        }
        assert!(usable_after(2, 199));
    }

    #[test]
    fn an_older_matte_at_two_hundred_milliseconds_is_not_usable() {
        assert!(!usable_after(2, 200));
        assert!(!usable_after(2, 250));
        assert!(!usable_after(6, 200));
    }

    /// Frames 1 ms apart (a burst after a stall, repeated stamps): the
    /// sequence caps how far back the time clause reaches.
    #[test]
    fn a_matte_with_near_equal_stamps_is_capped_by_sequence() {
        assert!(usable_after(6, 6));
        assert!(!usable_after(7, 7));
        assert!(!usable_after(u64::MAX - 10, 0));
    }

    /// A frame captured before its matte (time gone back): only the frame
    /// before is usable.
    #[test]
    fn time_gone_back_allows_only_the_frame_before() {
        let matte = matte_at(stamp_at(1, 10, 1000));
        assert!(matte.usable_for(stamp_at(1, 11, 990)));
        assert!(!matte.usable_for(stamp_at(1, 12, 990)));
    }

    /// The values decided in ADR-0028 (§3, and its amendment of 2026-12-20):
    /// the frame before always, an older matte under 200 ms and at most six
    /// frames older. A change is the maintainer's to decide, not a tuning
    /// knob.
    #[test]
    fn the_age_constants_are_the_decided_values() {
        assert_eq!(MATTE_FRAME_BEFORE, 1);
        assert_eq!(MATTE_AGE_TIME, Duration::from_millis(200));
        assert_eq!(MATTE_AGE_CAP_FRAMES, 6);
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
        assert!(cleared.alpha().iter().all(|&a| a == 0));
        assert!(!cleared.usable_for(stamp(1, 7)));
    }

    #[test]
    fn writing_alpha_clears_the_stamp() {
        let mut matte = matte_of(1, 7);
        matte.alpha_mut()[0] = 9;
        assert_eq!(matte.stamp(), None);
        assert!(!matte.usable_for(stamp(1, 7)));
        matte.commit(stamp(1, 8));
        assert_eq!(matte.stamp(), Some(stamp(1, 8)));
        assert_eq!(matte.alpha()[..2], [9, 200]);
    }

    #[test]
    fn copy_from_copies_weights_and_stamp_of_the_same_size_only() {
        let source = matte_of(1, 7);
        let mut copy = Matte::new(4, 3).unwrap();
        assert!(copy.copy_from(&source));
        assert_eq!(
            (copy.stamp(), copy.alpha()),
            (source.stamp(), source.alpha())
        );
        let mut other = Matte::new(3, 4).unwrap();
        other.commit(stamp(1, 7));
        assert!(!other.copy_from(&source));
        assert_eq!(other.stamp(), None);
    }

    #[test]
    fn debug_prints_no_weight() {
        let text = format!("{:?}", matte_of(1, 7));
        assert!(text.contains("width: 4") && text.contains("stamp: Some"));
        assert!(!text.contains("200"), "{text}");
    }

    proptest! {
        #[test]
        fn matte_usable_iff_same_generation_and_the_frame_before_or_young_and_near(
            matte_generation in 1_u64..4, frame_generation in 1_u64..4,
            matte_sequence in 0_u64..8, frame_sequence in 0_u64..16,
            matte_millis in 0_u64..400, frame_millis in 0_u64..400,
        ) {
            let matte = matte_at(stamp_at(matte_generation, matte_sequence, matte_millis));
            // The rule with its decided numbers, written apart from the code.
            let d = i128::from(frame_sequence) - i128::from(matte_sequence);
            let age = i128::from(frame_millis) - i128::from(matte_millis);
            let expected = matte_generation == frame_generation
                && d >= 0
                && (d <= 1 || ((0..200).contains(&age) && d <= 6));
            let frame = stamp_at(frame_generation, frame_sequence, frame_millis);
            prop_assert_eq!(matte.usable_for(frame), expected);
        }
    }
}
