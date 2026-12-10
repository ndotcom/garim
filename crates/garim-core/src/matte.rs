// SPDX-License-Identifier: GPL-3.0-or-later
//! The person matte the background effect composites under (ADR-0028), and
//! the bound on how old a matte may be for the frame it is used with.
//!
//! Invariants: a matte is usable only once it is stamped, and writing its
//! weights clears the stamp first, so a half-written matte is never used; it
//! is used for a frame only within [`MATTE_AGE_BOUND`] of the same capture
//! generation. The weights live in memory only and are never logged, written
//! or compared ([`Matte`]'s `Debug` prints its size and stamp, never them).

use std::fmt;

use crate::frame::FrameStamp;

/// How many frames of the capture sequence a matte may lag the frame it is
/// used for (ADR-0028): a matte is used for a frame only if it was run on
/// that frame or on one at most this many earlier, of the same capture
/// generation. A later frame gets no matte rather than an outline of where
/// the person was.
pub const MATTE_AGE_BOUND: u64 = 1;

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
    /// out only stamped mattes within the bound.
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
    /// captured `sequence` thirtieths of a second in.
    fn stamp(generation: u64, sequence: u64) -> FrameStamp {
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
        let time = CaptureTime::from_duration(Duration::from_millis(sequence.saturating_mul(33)));
        buffer
            .frame(fixed_generation(generation), sequence, time)
            .stamp()
    }

    fn matte_of(generation: u64, sequence: u64) -> Matte {
        let mut matte = Matte::new(4, 3).unwrap();
        matte.alpha_mut().fill(200);
        matte.commit(stamp(generation, sequence));
        matte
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
