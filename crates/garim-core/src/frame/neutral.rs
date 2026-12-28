// SPDX-License-Identifier: GPL-3.0-or-later
//! The neutral fill and the proof that it happened.
//!
//! `NeutralFilled`'s field is private to this module, so nothing else in the
//! crate, `frame.rs` included, can build one: the compiler rejects
//! `NeutralFilled(view)`, `Self(view)` and the constructor passed as a value
//! alike. The one maker, [`fill`], writes every byte before it wraps. This
//! file holds nothing but the fill, the type and its methods; a convention
//! test keeps it so.

use std::ops::Range;

use super::{FrameMut, FrameSize, PixelFormat};

/// Neutral fill for BGRA: B, G, R mid-grey and A opaque. Grey, not black:
/// black is the whole-frame cover, and the two must not look alike
/// (ADR-0004). OBS's Windows virtual camera fills mid-grey too when it has
/// no placeholder picture; softcam shows black before a sender sends. The
/// window's palette (`design/tokens.json`) does not govern a camera frame.
/// Decided by the coordinator under the maintainer's delegation,
/// 2026-12-26 (`docs/roadmap.md`); tests pin these exact bytes so a change
/// to them shows up in review.
const NEUTRAL_BGRA: [u8; 4] = [0x80, 0x80, 0x80, 0xFF];

/// A view whose every byte, padding included, held the neutral fill when it
/// was made. The only maker is [`fill`], so holding one proves the fill
/// happened. A cover may write over it afterwards, only through
/// [`NeutralFilled::cover_with`], which fills again if the cover fails; the
/// inner view itself is never handed out or swapped for another.
pub(crate) struct NeutralFilled<'a>(FrameMut<'a>);

/// Fills every byte of `out`, padding included, then wraps it.
pub(super) fn fill(mut out: FrameMut<'_>) -> NeutralFilled<'_> {
    write_neutral(&mut out);
    NeutralFilled(out)
}

/// Writes the neutral fill over every byte of the plane, padding included,
/// so nothing that was in the memory before survives.
fn write_neutral(view: &mut FrameMut<'_>) {
    match view.format {
        PixelFormat::Bgra8 => {
            // The pattern restarts at each row start, padding and any bytes
            // past the last row included. The stride is at least one row
            // (validated), so `max(1)` never changes it.
            let stride = view.plane.1.max(1);
            for row in view.plane.0.chunks_mut(stride) {
                for (byte, value) in row.iter_mut().zip(NEUTRAL_BGRA.iter().cycle()) {
                    *byte = *value;
                }
            }
        }
    }
}

impl<'a> NeutralFilled<'a> {
    /// Hands a reborrowed view to `write`, the cover. If `write` returns
    /// `Err`, every byte is filled again before the error is returned, so a
    /// cover that wrote part of the frame and then failed leaves nothing of
    /// what it wrote. The view does not outlive the call.
    pub(crate) fn cover_with<T, E>(
        &mut self,
        write: impl FnOnce(FrameMut<'_>) -> Result<T, E>,
    ) -> Result<T, E> {
        let result = write(self.0.reborrow());
        if result.is_err() {
            write_neutral(&mut self.0);
        }
        result
    }

    /// Pixel format.
    pub(crate) fn format(&self) -> PixelFormat {
        self.0.format
    }

    /// Dimensions.
    pub(crate) fn size(&self) -> FrameSize {
        self.0.size
    }

    /// Bytes and stride of the plane.
    pub(crate) fn plane(&self) -> (&[u8], usize) {
        self.0.plane()
    }

    /// The addresses the plane occupies.
    pub(crate) fn byte_range(&self) -> Range<usize> {
        self.0.byte_range()
    }

    /// The filled bytes, read-only, for as long as the memory was lent.
    pub(crate) fn into_bytes(self) -> &'a [u8] {
        self.0.into_plane()
    }
}
