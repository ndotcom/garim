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

use std::fs::{self, OpenOptions};
use std::io::{self, Cursor, Read, Write};
use std::path::Path;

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

/// The stored copy's file name in the configuration directory.
const STORED: &str = "own-cover.png";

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
/// padding, 1 to 512 a side. Made by [`read`] and [`load`], or by
/// [`Square::new`], which checks the same shape; its fields are private,
/// so [`save`] is never handed a square of another shape. Its `Debug`
/// prints the side only.
#[derive(Clone, PartialEq, Eq)]
pub struct Square {
    side: u32,
    rgba: Vec<u8>,
}

impl Square {
    /// `rgba` as a square of `side`: `None` unless `side` is 1 to 512
    /// (`garim_render::OWN_SIDE`) and `rgba.len() == side * side * 4`.
    pub fn new(side: u32, rgba: Vec<u8>) -> Option<Square> {
        // The range first: no arithmetic on a side that could overflow a
        // 32-bit `usize`.
        if !(1..=garim_render::OWN_SIDE).contains(&side) {
            return None;
        }
        let length = usize::try_from(side).ok()?.pow(2).checked_mul(4)?;
        (rgba.len() == length).then_some(Square { side, rgba })
    }

    /// The side in pixels, 1 to 512.
    pub fn side(&self) -> u32 {
        self.side
    }

    /// The pixels: `side * side * 4` bytes of straight RGBA.
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }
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
    let (width, height, rgba) = decoded(|| {
        if bytes.starts_with(PNG_SIGNATURE) {
            png_rgba(bytes)
        } else if bytes.starts_with(JPEG_SIGNATURE) {
            jpeg_rgba(bytes)
        } else {
            Err(Refused::NotAPicture)
        }
    })?;
    let (side, rgba) =
        garim_render::square_rgba(width, height, &rgba).ok_or(Refused::NotAPicture)?;
    let artwork = Artwork::new(side, rgba.clone()).ok_or(Refused::NotAPicture)?;
    if !artwork.draws_anything() {
        return Err(Refused::Empty);
    }
    Square::new(side, rgba).ok_or(Refused::NotAPicture)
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

/// Writes `square` as the stored copy `own-cover.png` in `dir` (made if
/// missing): encoded as an 8-bit RGBA PNG, written to the sibling
/// `own-cover.png.<pid>.tmp`, synced, and renamed over the copy, so a
/// reader never sees half a file. On failure the sibling is removed and
/// the old copy, if any, is left as it was. Siblings that killed processes
/// left (each a copy of the user's picture) are removed first.
pub fn save(dir: &Path, square: &Square) -> io::Result<()> {
    let png = encoded(square)?;
    fs::create_dir_all(dir)?;
    remove_left_overs(dir);
    let temp = dir.join(format!("{STORED}.{}.tmp", std::process::id()));
    // Only this process writes this name; a file there is from a crashed
    // run with the same process id.
    let _ = fs::remove_file(&temp);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let written = file
        .write_all(&png)
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&temp, dir.join(STORED)));
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

/// `square` as PNG bytes.
fn encoded(square: &Square) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, square.side, square.side);
    encoder.set_color(ColorType::Rgba);
    encoder.set_depth(BitDepth::Eight);
    let mut writer = encoder.write_header().map_err(io::Error::other)?;
    writer
        .write_image_data(&square.rgba)
        .map_err(io::Error::other)?;
    writer.finish().map_err(io::Error::other)?;
    Ok(bytes)
}

/// The stored copy in `dir`, accepted only as `save` writes it: a regular
/// file (asked before it is opened; a link, a directory or a FIFO is
/// refused unopened) holding an 8-bit RGBA PNG, square, 1 to 512 a side, not interlaced, read through the
/// same bound as a picture file and decoded with no transformation; the
/// pixels as they are. A missing copy is `None` with no log line (the
/// ordinary state of a user who never chose a picture); any other failure
/// is `None` after one warning naming its kind only. Also removes the
/// siblings other processes left.
pub fn load(dir: &Path) -> Option<Square> {
    remove_left_overs(dir);
    let path = dir.join(STORED);
    // Asked before opening, of the name itself (a link is not followed):
    // a FIFO's open would wait for a writer for ever, and a link or a
    // directory is not a copy `save` wrote.
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_file() => {}
        Ok(_) => return refused_copy(Refused::Unreadable),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(_) => return refused_copy(Refused::Unreadable),
    }
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return None,
        Err(_) => return refused_copy(Refused::Unreadable),
    };
    match bounded(file).and_then(|bytes| stored_square(&bytes)) {
        Ok(square) => Some(square),
        Err(kind) => refused_copy(kind),
    }
}

fn refused_copy(kind: Refused) -> Option<Square> {
    tracing::warn!(?kind, "the stored own cover was not taken");
    None
}

fn stored_square(bytes: &[u8]) -> Result<Square, Refused> {
    let (side, rgba) = decoded(|| {
        let mut decoder = png::Decoder::new_with_limits(Cursor::new(bytes), png::Limits::default());
        let info = decoder
            .read_header_info()
            .map_err(|_| Refused::NotAPicture)?;
        let side = info.width;
        let as_saved = info.color_type == ColorType::Rgba
            && info.bit_depth == BitDepth::Eight
            && info.height == side
            && !info.interlaced;
        if !as_saved {
            return Err(Refused::NotAPicture);
        }
        if !(1..=garim_render::OWN_SIDE).contains(&side) {
            return Err(Refused::TooWide);
        }
        decoder.set_transformations(Transformations::IDENTITY);
        let (_, _, rgba) = first_frame(decoder)?;
        Ok((side, rgba))
    })?;
    Square::new(side, rgba).ok_or(Refused::NotAPicture)
}

/// Runs a third-party decoder on bytes Garim did not make. A panic inside
/// it is a refusal: the decoders are not ours, and the pinned JPEG decoder
/// is known to panic on hostile input (zune-jpeg 0.5.15, issue #409 of
/// its repository; ADR-0030). Only decoder calls and Garim's panic-free
/// lines around them go in here; the square, its checks and the reduction
/// stay outside, so a panic of Garim's own still unwinds. The panic's
/// message goes to standard error through the default hook: a place in
/// the decoder and buffer lengths, never the file's path, name or pixels.
/// `AssertUnwindSafe`: the closure borrows the input bytes and owns its
/// decoder, which is dropped with the unwind and never reused.
fn decoded<T>(decode: impl FnOnce() -> Result<T, Refused>) -> Result<T, Refused> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(decode))
        .unwrap_or(Err(Refused::NotAPicture))
}

/// Removes the stored copy in `dir`; a missing copy is `Ok`.
pub fn remove(dir: &Path) -> io::Result<()> {
    match fs::remove_file(dir.join(STORED)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Removes `own-cover.png.<digits>.tmp` in `dir` other than this
/// process's own, best effort: each is a copy of the user's picture that
/// a killed process left.
fn remove_left_overs(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let prefix = format!("{STORED}.");
    let own = std::process::id().to_string();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|it| it.strip_prefix(&prefix))
            .and_then(|it| it.strip_suffix(".tmp"))
        else {
            continue;
        };
        if pid != own && !pid.is_empty() && pid.bytes().all(|byte| byte.is_ascii_digit()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

// The path is named because the fuzz target includes this file by path,
// and rustfmt would otherwise look for the tests beside that target.
#[cfg(test)]
#[path = "own_cover/tests.rs"]
mod tests;
