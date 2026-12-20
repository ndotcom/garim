// SPDX-License-Identifier: GPL-3.0-or-later
//! The output frame type, the proof of publication, and their one maker each.
//!
//! `OutputFrame`'s and `Published`'s fields are private to this module, so
//! outside it the compiler rejects every way of building one (literal, alias,
//! turbofish, macro); `#![forbid(unsafe_code)]` rejects a transmute. The one
//! constructor of `OutputFrame`, [`from_filled`], takes a [`NeutralFilled`]
//! view, which exists only after every byte was filled. A frame made with the
//! wrong label is therefore still neutral bytes, never raw or stale ones. The
//! one maker of `Published` is [`OutputFrame::publish`], which consumes the
//! frame. This file holds nothing but the two types, their read accessors,
//! their `Debug`, `neutral`, `publish` and `from_filled`; a convention test
//! keeps it so.

use std::fmt;

use super::{Fallback, Note, OutputLoan, SlotId, WrongSlot};
use crate::frame::{FrameSize, NeutralFilled, PixelFormat};
use crate::signal::PolicyOutput;

/// A finished output frame, ready for the preview and, through
/// [`OutputFrame::publish`], the transport.
///
/// ```compile_fail
/// use garim_core::{FrameBuffer, FrameSize, OutputFrame, OutputLoan, PixelFormat};
/// let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
/// let output = OutputFrame::neutral(OutputLoan::new(buffer.frame_mut()));
/// let _ = output.frame;
/// ```
///
/// ```
/// use garim_core::{FrameBuffer, FrameSize, OutputFrame, OutputLoan, PixelFormat};
/// let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
/// let output = OutputFrame::neutral(OutputLoan::new(buffer.frame_mut()));
/// let _ = output.policy();
/// ```
pub struct OutputFrame<'a> {
    frame: NeutralFilled<'a>,
    policy: PolicyOutput,
    fallback: Option<Fallback>,
    note: Note,
}

impl<'a> OutputFrame<'a> {
    /// The neutral frame in `out`: overwrites every byte, padding included.
    /// `policy()` is `Neutral` and `fallback()` is `None`.
    pub fn neutral(out: OutputLoan<'a>) -> OutputFrame<'a> {
        from_filled(
            out.frame.into_neutral(),
            PolicyOutput::Neutral,
            None,
            Note::Plain,
        )
    }

    /// Pixel format.
    pub fn format(&self) -> PixelFormat {
        self.frame.format()
    }

    /// Dimensions.
    pub fn size(&self) -> FrameSize {
        self.frame.size()
    }

    /// Bytes and stride of the plane, for the preview.
    pub fn plane(&self) -> (&[u8], usize) {
        self.frame.plane()
    }

    /// The decision the frame was made under, not a statement about its
    /// pixels. `Neutral` whenever [`compose`](crate::compose) fell back.
    pub fn policy(&self) -> PolicyOutput {
        self.policy
    }

    /// Why [`compose`](crate::compose) sent the neutral frame, if it did.
    pub fn fallback(&self) -> Option<Fallback> {
        self.fallback
    }

    /// True when `policy()` is `Neutral`.
    pub fn is_neutral(&self) -> bool {
        self.policy == PolicyOutput::Neutral
    }

    /// True when the picture is a kept frame the cover sent again at the
    /// policy's request ([`CoverPlan::stand`](crate::CoverPlan::stand)), not
    /// this capture's. `policy()` is then `Covered` or `Holding`; never true
    /// for a neutral frame.
    pub fn stood(&self) -> bool {
        matches!(self.note, Note::Stood { .. })
    }

    /// True when the frame stood ([`OutputFrame::stood`]) on a kept frame
    /// that was drawn with a region left undrawn, so a face may show in it
    /// without its mask ([`CoverInput::stood_with_undrawn`](crate::CoverInput::stood_with_undrawn)).
    /// Implies `stood()`; never true for a neutral frame.
    pub fn stood_with_undrawn(&self) -> bool {
        self.note == Note::Stood { undrawn: true }
    }

    /// True when the cover drew at least one `Mask` region as its blur
    /// instead of the mask ([`CoverInput::blurred_instead_of_mask`](crate::CoverInput::blurred_instead_of_mask)),
    /// for the window's note. `policy()` is then `Covered` or `Holding`;
    /// never true for a neutral frame or a frame that stood.
    pub fn blurred_instead_of_mask(&self) -> bool {
        self.note == Note::BlurredInsteadOfMask
    }

    /// True when the cover left at least one region of this live frame as
    /// the frame is, so a face may show in it without its mask
    /// ([`CoverInput::left_undrawn`](crate::CoverInput::left_undrawn)), for
    /// the window's note. `policy()` is then `Covered` or `Holding`; never
    /// true for a neutral frame or a frame that stood.
    pub fn left_undrawn(&self) -> bool {
        self.note == Note::LeftUndrawn
    }

    /// Consumes the frame and returns the proof that it may be sent from the
    /// slot `lent`. Fails with [`WrongSlot`], publishing nothing, unless
    /// `lent` is the [`OutputLoan::id`] of the loan the frame was written in.
    pub fn publish(self, lent: SlotId) -> Result<Published<'a>, WrongSlot> {
        let slot = SlotId::of(self.frame.byte_range());
        if slot != lent {
            return Err(WrongSlot);
        }
        let stood = self.stood();
        let stood_with_undrawn = self.stood_with_undrawn();
        let left_undrawn = self.left_undrawn();
        Ok(Published {
            bytes: self.frame.into_bytes(),
            slot,
            policy: self.policy,
            fallback: self.fallback,
            stood,
            stood_with_undrawn,
            left_undrawn,
        })
    }
}

impl fmt::Debug for OutputFrame<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutputFrame")
            .field("format", &self.frame.format())
            .field("size", &self.frame.size())
            .field("policy", &self.policy)
            .field("fallback", &self.fallback)
            .field("stood", &self.stood())
            .field("stood_with_undrawn", &self.stood_with_undrawn())
            .field("blurred_instead_of_mask", &self.blurred_instead_of_mask())
            .field("left_undrawn", &self.left_undrawn())
            .finish()
    }
}

/// Proof that a composed frame left `garim-core` for the slot it was written
/// in. Made only by [`OutputFrame::publish`]; not `Clone`, `Copy` or
/// `Default`. It holds the shared borrow of the slot's bytes, so nothing in
/// safe code can write the slot while it lives, and the bytes are readable
/// only through it: once the token is dropped, nothing frozen remains.
///
/// What stays a convention, for a test in `garim-vcam` and the privacy
/// review to check: a transport's `send_with` copies exactly
/// [`Published::bytes`] from its staging buffer into driver memory while
/// the proof lives, and nothing else of the staging buffer.
///
/// ```compile_fail
/// fn forge<'a>(bytes: &'a [u8], slot: garim_core::SlotId) -> garim_core::Published<'a> {
///     garim_core::Published { bytes, slot, policy: garim_core::PolicyOutput::NoPerson, fallback: None }
/// }
/// ```
///
/// ```
/// fn _takes(_: garim_core::Published<'_>) {}
/// ```
pub struct Published<'a> {
    bytes: &'a [u8],
    slot: SlotId,
    policy: PolicyOutput,
    fallback: Option<Fallback>,
    stood: bool,
    stood_with_undrawn: bool,
    left_undrawn: bool,
}

impl<'a> Published<'a> {
    /// The whole slot, stride padding included: what the transport sends.
    /// Borrowed from the token, so the bytes are readable through it only.
    pub fn bytes(&self) -> &[u8] {
        self.bytes
    }

    /// The slot the frame was written in.
    pub fn slot(&self) -> SlotId {
        self.slot
    }

    /// The decision the frame was made under, as [`OutputFrame::policy`].
    pub fn policy(&self) -> PolicyOutput {
        self.policy
    }

    /// Why the frame is neutral, if it is, as [`OutputFrame::fallback`].
    pub fn fallback(&self) -> Option<Fallback> {
        self.fallback
    }

    /// Whether the picture is a kept frame sent again, as
    /// [`OutputFrame::stood`].
    pub fn stood(&self) -> bool {
        self.stood
    }

    /// Whether the kept frame sent again had a region left undrawn, as
    /// [`OutputFrame::stood_with_undrawn`].
    pub fn stood_with_undrawn(&self) -> bool {
        self.stood_with_undrawn
    }

    /// Whether a region of this live frame was left undrawn, as
    /// [`OutputFrame::left_undrawn`].
    pub fn left_undrawn(&self) -> bool {
        self.left_undrawn
    }
}

/// Prints the length, never the bytes, and not the slot's addresses.
impl fmt::Debug for Published<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Published")
            .field("len", &self.bytes.len())
            .field("policy", &self.policy)
            .field("fallback", &self.fallback)
            .field("stood", &self.stood)
            .field("stood_with_undrawn", &self.stood_with_undrawn)
            .field("left_undrawn", &self.left_undrawn)
            .finish()
    }
}

/// Wraps a view that was neutral-filled, and that a cover may have written
/// over since, under `policy`, `fallback` and `note`.
pub(super) fn from_filled<'a>(
    filled: NeutralFilled<'a>,
    policy: PolicyOutput,
    fallback: Option<Fallback>,
    note: Note,
) -> OutputFrame<'a> {
    OutputFrame {
        frame: filled,
        policy,
        fallback,
        note,
    }
}
