// SPDX-License-Identifier: GPL-3.0-or-later
//! Motion-JPEG frames to BGRA, inside the backend (ADR-0016).
//!
//! Most UVC cameras leave the Huffman tables out of their frames (USB
//! Video Class, Motion-JPEG payload) and expect the standard ones of JPEG
//! Annex K.3. `zune-jpeg` fills empty table slots with those only for a
//! frame that carries an `AVI1` `APP0` segment, as libjpeg-turbo fills them
//! for every frame, so [`with_marker`] inserts that nine-byte segment after
//! the start-of-image marker of every frame, into a buffer allocated at
//! open, and parses nothing (ADR-0016, maintainer 2026-12-01). A frame that
//! already has the tables or the marker decodes as before: the decoder only
//! fills slots that are empty.
//!
//! The decoder runs in strict mode, which is narrower than its name: it
//! turns only a read past the end of the data into an error, and only where
//! an MCU row starts (`zune-jpeg` 0.5.15 `mcu.rs` L201-209; the lenient
//! mode fills the rest with grey and succeeds). libyuv, which Chromium
//! decodes camera frames with, rejects a truncated frame; FFmpeg (and OBS
//! through it) decodes what is there. So:
//! - a frame the decoder rejects is skipped;
//! - a frame cut short with no end marker is rejected unless the cut falls
//!   inside its last MCU row;
//! - a frame cut short but closed by an end marker can be accepted: the
//!   decoder reads zero bits after the marker (`bitstream.rs` L241-249),
//!   so the missing part is decoded from padding;
//! - the decoder can also return success without writing every row (a
//!   second start-of-scan after one holding every component, `mcu.rs`
//!   L265-267; a table, comment or application segment inside the scan,
//!   L268-274). The picture buffer is cleared before every decode, so a
//!   pixel of an accepted picture is one this decode wrote, or zero, and
//!   never one of an earlier frame.
//!
//! Data after the end-of-image marker (UVC padding) is never read, and a
//! frame whose data is whole but whose end-of-image marker is missing
//! decodes, as FFmpeg's "EOI missing, emulating" does.
//!
//! The decoder's limits are the granted size, so a header claiming a
//! larger picture fails before the decoder allocates for it; a smaller one
//! fails the size check before the scan is decoded. A frame that fails in
//! any way is skipped by the caller (one bad frame never ends the stream).
//!
//! The decode allocates inside `zune-jpeg` on every frame: the one
//! per-frame allocation the hot path allows (ADR-0016, `rust.md`). The
//! marker buffer and the BGRA picture are allocated once, at open.

use garim_core::FrameSize;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

use crate::convert::{ColourRange, Plane, SourcePicture, SourcePlanes};

/// `APP0`, length 7, `AVI1\0`: the segment that tells `zune-jpeg` the
/// frame is Motion-JPEG.
const AVI1: [u8; 9] = [0xFF, 0xE0, 0x00, 0x07, b'A', b'V', b'I', b'1', 0x00];
/// The start-of-image marker.
const SOI: [u8; 2] = [0xFF, 0xD8];
/// Bytes per BGRA pixel.
const BGRA: usize = 4;

/// `frame` with the `AVI1` segment after its start-of-image marker, written
/// into `scratch`; `None` when `frame` does not begin with that marker or
/// the result does not fit `scratch`.
pub(crate) fn with_marker<'a>(frame: &[u8], scratch: &'a mut [u8]) -> Option<&'a [u8]> {
    let rest = frame.strip_prefix(&SOI)?;
    let marked = scratch.get_mut(..frame.len().checked_add(AVI1.len())?)?;
    let (head, tail) = marked.split_at_mut(SOI.len() + AVI1.len());
    let (soi, avi1) = head.split_at_mut(SOI.len());
    soi.copy_from_slice(&SOI);
    avi1.copy_from_slice(&AVI1);
    tail.copy_from_slice(rest);
    Some(marked)
}

/// The decoder's options for a camera granted `size`: BGRA out, strict,
/// no picture larger than `size`.
pub(crate) fn options(size: FrameSize) -> DecoderOptions {
    DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::BGRA)
        .set_strict_mode(true)
        .set_max_width(size.width() as usize)
        .set_max_height(size.height() as usize)
}

/// A zeroed buffer of `len` bytes, or `None` when it cannot be allocated.
fn zeroed(len: usize) -> Option<Vec<u8>> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(len).ok()?;
    buffer.resize(len, 0);
    Some(buffer)
}

/// The buffers of one camera's decode, allocated at open.
pub(crate) struct Decoder {
    size: FrameSize,
    options: DecoderOptions,
    /// A frame with the `AVI1` segment: the largest buffer plus nine bytes.
    marked: Vec<u8>,
    /// The decoded picture, `width × 4` bytes a row.
    bgra: Vec<u8>,
}

impl Decoder {
    /// Buffers for frames of at most `largest_frame` bytes decoding to
    /// `size`; `None` when they cannot be allocated.
    pub(crate) fn new(size: FrameSize, largest_frame: u32) -> Option<Decoder> {
        let marked = usize::try_from(largest_frame)
            .ok()?
            .checked_add(AVI1.len())?;
        let pixels = (size.width() as usize).checked_mul(size.height() as usize)?;
        Some(Decoder {
            size,
            options: options(size),
            marked: zeroed(marked)?,
            bgra: zeroed(pixels.checked_mul(BGRA)?)?,
        })
    }

    /// The BGRA picture of `frame` at the granted size, or `None` when the
    /// decoder rejects it or its header states another size (checked
    /// between the header and the scan, so such a picture is never
    /// decoded). Every pixel of an accepted picture was written by this
    /// decode or is zero, never a pixel of an earlier frame; a frame cut
    /// short but closed by an end marker can be accepted, its missing part
    /// decoded from padding (module comment).
    pub(crate) fn decode(&mut self, frame: &[u8]) -> Option<SourcePicture<'_>> {
        let marked = with_marker(frame, &mut self.marked)?;
        let mut decoder = JpegDecoder::new_with_options(ZCursor::new(marked), self.options);
        decoder.decode_headers().ok()?;
        let granted = (self.size.width() as usize, self.size.height() as usize);
        if decoder.dimensions() != Some(granted) {
            return None;
        }
        // `decode_into` can return `Ok` without writing every row (module
        // comment); the rows it leaves stay zero, not the earlier frame's.
        self.bgra.fill(0);
        decoder.decode_into(&mut self.bgra).ok()?;
        Some(SourcePicture {
            size: self.size,
            planes: SourcePlanes::Bgra(Plane {
                bytes: &self.bgra,
                stride: granted.0.checked_mul(BGRA)?,
            }),
            range: ColourRange::Full,
            matrix: None,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests;
