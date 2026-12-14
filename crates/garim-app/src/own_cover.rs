// SPDX-License-Identifier: GPL-3.0-or-later
//! The user's own picture as a cover (ADR-0030): the reader of a file the
//! user picked, which is untrusted input, and the one normalised copy kept
//! in the configuration directory (`own-cover.png`).
//!
//! The reader takes at most [`MAX_BYTES`] and refuses a side above
//! [`MAX_SIDE`] from the header, before memory is taken for pixels; PNG
//! and JPEG are told apart by their signature. The picture is cropped to
//! its centre square and reduced to at most 512 a side
//! (`garim_render::square_rgba`). A picture with nothing to draw is the
//! one refusal by content. No path, name or size of the user's file is
//! logged: a refusal logs its kind and nothing else.
//!
//! This file names nothing of its crate outside its tests: the fuzz target
//! `fuzz/fuzz_targets/own_cover.rs` compiles it by path.

use std::io::{Cursor, Read};

use garim_render::Artwork;
use png::{BitDepth, ColorType, Transformations};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::bytestream::ZCursor;
use zune_jpeg::zune_core::colorspace::ColorSpace;
use zune_jpeg::zune_core::options::DecoderOptions;

/// The most bytes of a picture file that are read.
pub const MAX_BYTES: u64 = 15 * 1024 * 1024;

/// The longest side of a picture file that is decoded, in pixels.
pub const MAX_SIDE: u32 = 4096;

/// The JPEG format's own largest dimension: the decoder's limit set to it
/// is no limit, so that a large picture reaches Garim's own check and is
/// told from a broken file (the decoder answers its limit with the same
/// error as a broken header).
const JPEG_LARGEST: usize = 65535;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG_SIGNATURE: &[u8] = b"\xFF\xD8\xFF";

/// Why a picture was not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The file could not be read.
    Unreadable,
    /// The file holds more than [`MAX_BYTES`].
    TooLarge,
    /// A side is longer than [`MAX_SIDE`].
    TooWide,
    /// Not a PNG or JPEG this reader decodes, or cut short.
    NotAPicture,
    /// Every pixel of the square is fully transparent: nothing to draw.
    Empty,
}

/// The normalised square of a picture: straight RGBA, row-major, no
/// padding, at most 512 a side. Its `Debug` prints the side only.
#[derive(Clone, PartialEq, Eq)]
pub struct Square {
    /// The side in pixels, 1 to 512.
    pub side: u32,
    /// `side * side * 4` bytes.
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Square {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Square")
            .field("side", &self.side)
            .finish_non_exhaustive()
    }
}

/// Reads at most `MAX_BYTES + 1` from `file` (so an endless or growing
/// stream ends as `TooLarge`, whatever its metadata said), then decodes
/// PNG or JPEG by the bytes' signature and makes the square. Fails as
/// [`Refused`] says, after one warning that names the kind only.
pub fn read(file: impl Read) -> Result<Square, Refused> {
    let result = bounded(file).and_then(|bytes| square_of(&bytes));
    if let Err(kind) = result {
        tracing::warn!(?kind, "the picture was not taken");
    }
    result
}

fn square_of(bytes: &[u8]) -> Result<Square, Refused> {
    let (width, height, rgba) = if bytes.starts_with(PNG_SIGNATURE) {
        png_rgba(bytes)?
    } else if bytes.starts_with(JPEG_SIGNATURE) {
        jpeg_rgba(bytes)?
    } else {
        return Err(Refused::NotAPicture);
    };
    let (side, rgba) =
        garim_render::square_rgba(width, height, &rgba).ok_or(Refused::NotAPicture)?;
    let artwork = Artwork::new(side, rgba.clone()).ok_or(Refused::NotAPicture)?;
    if !artwork.draws_anything() {
        return Err(Refused::Empty);
    }
    Ok(Square { side, rgba })
}

/// At most `MAX_BYTES` of `file`; one byte more is `TooLarge`.
fn bounded(file: impl Read) -> Result<Vec<u8>, Refused> {
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Refused::Unreadable)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Refused::TooLarge);
    }
    Ok(bytes)
}

/// A PNG as width, height and straight RGBA. The header is checked
/// against [`MAX_SIDE`] before any pixel buffer is made. Palette, low
/// depths and `tRNS` are expanded, 16 bits stripped and an alpha channel
/// added; grey with alpha is widened here. An animated PNG gives its
/// still image (its first frame).
fn png_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), Refused> {
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(bytes), png::Limits::default());
    let (width, height) = decoder
        .read_header_info()
        .map_err(|_| Refused::NotAPicture)?
        .size();
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(Refused::TooWide);
    }
    decoder.set_transformations(
        Transformations::EXPAND | Transformations::STRIP_16 | Transformations::ALPHA,
    );
    let (colour, depth, pixels) = first_frame(decoder)?;
    let rgba = match (colour, depth) {
        (ColorType::Rgba, BitDepth::Eight) => pixels,
        (ColorType::GrayscaleAlpha, BitDepth::Eight) => pixels
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|&[grey, alpha]| [grey, grey, grey, alpha])
            .collect(),
        _ => return Err(Refused::NotAPicture),
    };
    Ok((width, height, rgba))
}

/// The first frame `decoder` gives, with its colour type and depth.
fn first_frame(
    decoder: png::Decoder<Cursor<&[u8]>>,
) -> Result<(ColorType, BitDepth, Vec<u8>), Refused> {
    let mut reader = decoder.read_info().map_err(|_| Refused::NotAPicture)?;
    let size = reader.output_buffer_size().ok_or(Refused::NotAPicture)?;
    let mut pixels = vec![0; size];
    let frame = reader
        .next_frame(&mut pixels)
        .map_err(|_| Refused::NotAPicture)?;
    pixels.truncate(frame.buffer_size());
    Ok((frame.color_type, frame.bit_depth, pixels))
}

/// A JPEG as width, height and RGBA (opaque). The headers are read
/// first and the dimensions checked against [`MAX_SIDE`] here, the only
/// gate on a JPEG's size, so a larger one is never decoded. CMYK and YCCK
/// are converted by the decoder.
fn jpeg_rgba(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), Refused> {
    // Strict: a file cut short fails instead of decoding grey rows.
    let options = DecoderOptions::default()
        .set_max_width(JPEG_LARGEST)
        .set_max_height(JPEG_LARGEST)
        .set_strict_mode(true)
        // RGB, widened here: zune-jpeg 0.5.15's CMYK to RGBA conversion
        // walks four-byte pixels in steps of three (`worker.rs`,
        // `color_convert_cymk_to_rgb::<4>`), so it leaves the alpha unset
        // and the colours shifted; its RGB output is right for every source.
        .jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder.decode_headers().map_err(|_| Refused::NotAPicture)?;
    let (width, height) = decoder.dimensions().ok_or(Refused::NotAPicture)?;
    let side = |it: usize| u32::try_from(it).map_err(|_| Refused::TooWide);
    let (width, height) = (side(width)?, side(height)?);
    if width > MAX_SIDE || height > MAX_SIDE {
        return Err(Refused::TooWide);
    }
    let rgb = decoder.decode().map_err(|_| Refused::NotAPicture)?;
    let rgba = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|&[r, g, b]| [r, g, b, 0xFF])
        .collect();
    Ok((width, height, rgba))
}

#[cfg(test)]
mod tests;
