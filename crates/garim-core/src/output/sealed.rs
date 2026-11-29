// SPDX-License-Identifier: GPL-3.0-or-later
//! The output frame type and its one constructor.
//!
//! `OutputFrame`'s fields are private to this module, so outside it the
//! compiler rejects every way of building one (literal, alias, turbofish,
//! macro); `#![forbid(unsafe_code)]` rejects a transmute. The one constructor,
//! [`from_filled`], takes a [`NeutralFilled`] view, which exists only after
//! every byte was filled. A frame made with the wrong label is therefore
//! still neutral bytes, never raw or stale ones. This file holds nothing but
//! the type, its read accessors, its `Debug` and that constructor; a
//! convention test keeps it so.

use std::fmt;

use super::Fallback;
use crate::frame::{FrameMut, FrameSize, NeutralFilled, PixelFormat};
use crate::signal::PolicyOutput;

/// A finished output frame, ready for the transport and the preview.
///
/// ```compile_fail
/// use garim_core::{FrameBuffer, FrameSize, OutputFrame, PixelFormat};
/// let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
/// let output = OutputFrame::neutral(buffer.frame_mut());
/// let _ = output.frame;
/// ```
///
/// ```
/// use garim_core::{FrameBuffer, FrameSize, OutputFrame, PixelFormat};
/// let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, FrameSize::new(2, 2).unwrap()).unwrap();
/// let output = OutputFrame::neutral(buffer.frame_mut());
/// let _ = output.policy();
/// ```
pub struct OutputFrame<'a> {
    frame: NeutralFilled<'a>,
    policy: PolicyOutput,
    fallback: Option<Fallback>,
}

impl<'a> OutputFrame<'a> {
    /// The neutral frame in `out`: overwrites every byte of every plane,
    /// padding included. `policy()` is `Neutral` and `fallback()` is `None`.
    pub fn neutral(out: FrameMut<'a>) -> OutputFrame<'a> {
        from_filled(out.into_neutral(), PolicyOutput::Neutral, None)
    }

    /// Pixel format.
    pub fn format(&self) -> PixelFormat {
        self.frame.format()
    }

    /// Dimensions.
    pub fn size(&self) -> FrameSize {
        self.frame.size()
    }

    /// Bytes and stride of plane `index`, or `None` past the last plane.
    pub fn plane(&self, index: usize) -> Option<(&[u8], usize)> {
        self.frame.plane(index)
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
}

impl fmt::Debug for OutputFrame<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutputFrame")
            .field("format", &self.frame.format())
            .field("size", &self.frame.size())
            .field("policy", &self.policy)
            .field("fallback", &self.fallback)
            .finish()
    }
}

/// Wraps a view that was neutral-filled, and that a cover may have written
/// over since, under `policy` and `fallback`.
pub(super) fn from_filled<'a>(
    filled: NeutralFilled<'a>,
    policy: PolicyOutput,
    fallback: Option<Fallback>,
) -> OutputFrame<'a> {
    OutputFrame {
        frame: filled,
        policy,
        fallback,
    }
}
