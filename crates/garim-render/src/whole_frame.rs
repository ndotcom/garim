// SPDX-License-Identifier: GPL-3.0-or-later
//! The background effect's picture (배경 이미지, ADR-0028; first made for
//! issue #50): handed in at any size, fitted once to the frame size off the
//! frame path, then copied by [`crate::FrameCover`].
//!
//! The fit crops about the centre to fill: scale by the larger of the two
//! side ratios and cut the overflow evenly, as Jitsi Meet's virtual
//! background does (`scale = max(tw/iw, th/ih)`, a centred source
//! rectangle,
//! <https://github.com/jitsi/jitsi-meet/blob/2dbd499d3628b67cfa684778cf83cbad3e1594cf/react/features/stream-effects/virtual-background/utils.ts#L24-L79>),
//! and as CSS `object-fit: cover` with the default `object-position`
//! (<https://drafts.csswg.org/css-images-3/#valdef-object-fit-cover>), and
//! as Garim crops the camera picture (ADR-0017). It neither stretches nor
//! letterboxes, which OBS offers instead
//! (<https://github.com/obsproject/obs-studio/blob/31.0.0/libobs/obs-scene.c#L462-L526>):
//! a distorted room, or bars that read as a fault.
//!
//! Reducing averages the area under each output pixel, a source pixel cut
//! by its edge weighted by the part covered; enlarging is bilinear. That
//! is FFmpeg libswscale's `SWS_AREA` ("area averaging ... downscale only,
//! for upscale it is bilinear",
//! <https://github.com/FFmpeg/FFmpeg/blob/n6.1/libswscale/utils.c#L376>)
//! and OpenCV's `INTER_AREA`, "preferred ... for image decimation, as it
//! gives moire'-free results"
//! (<https://github.com/opencv/opencv/blob/4.10.0/modules/imgproc/include/opencv2/imgproc.hpp#L255>).
//! Pillow's `BOX` weighs each source pixel wholly in or out instead
//! (<https://github.com/python-pillow/Pillow/blob/11.0.0/src/libImaging/Resample.c#L231-L256>);
//! a wider kernel than either would be more code for a picture shown only
//! while no face is found. Positions are exact integers and weights fixed
//! point, so the output is the same on every platform.

use std::fmt;
use std::sync::Arc;

use garim_core::{FrameSize, StageError};

use crate::frame_cover::FATAL;

/// A picture for the background effect: tightly packed BGRA (`width * 4`
/// bytes a row, no padding), decoded by the caller. Its alpha is ignored:
/// the cover is opaque. The bytes are taken as sRGB and drawn as they are;
/// no colour management is done (an embedded profile is the decoder's to
/// apply or drop).
pub struct CoverPicture {
    width: u32,
    height: u32,
    bgra: Arc<[u8]>,
}

impl CoverPicture {
    /// Takes `bgra`, `width` by `height` pixels. Returns `None` when a side
    /// is zero or `bgra.len()` is not `width * height * 4`. It sets no limit
    /// on the picture's size: the caller's decoder bounds it, and
    /// [`FittedPicture::fit`]'s cost grows with the picture.
    pub fn new(width: u32, height: u32, bgra: Arc<[u8]>) -> Option<CoverPicture> {
        let len = usize::try_from(width)
            .ok()?
            .checked_mul(usize::try_from(height).ok()?)?
            .checked_mul(4)?;
        (width > 0 && height > 0 && bgra.len() == len).then_some(CoverPicture {
            width,
            height,
            bgra,
        })
    }
}

/// Prints the size only.
impl fmt::Debug for CoverPicture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CoverPicture")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// A [`CoverPicture`] fitted to one frame size: tightly packed BGRA of
/// exactly that size, alpha 0xFF in every pixel. Shared, so every cover
/// built for the size copies from the same pixels.
#[derive(Clone)]
pub struct FittedPicture {
    size: FrameSize,
    bgra: Arc<[u8]>,
}

impl FittedPicture {
    /// Fits `picture` to `size` as CSS `object-fit: cover` does: scaled by
    /// the larger of the two side ratios, so it fills the frame, and the
    /// overflow cut evenly from both ends of the longer side. Allocates the
    /// fitted pixels (`size` times four bytes); made off the frame path.
    ///
    /// Fails (stage `Render`, `Fatal`, as [`crate::FrameCover::new`] for
    /// the same size) only when `size`'s byte count overflows `usize`, which
    /// no frame size can on a 64-bit target.
    pub fn fit(picture: &CoverPicture, size: FrameSize) -> Result<FittedPicture, StageError> {
        let len = byte_len(size).ok_or(FATAL)?;
        let (width, height) = (size.width(), size.height());
        // The scale `num / den`: the larger of `width / picture.width` and
        // `height / picture.height`, compared without division.
        let wider = u64::from(width) * u64::from(picture.height)
            >= u64::from(height) * u64::from(picture.width);
        let scale = if wider {
            (width, picture.width)
        } else {
            (height, picture.height)
        };
        let columns = taps(picture.width, width, scale);
        let rows = taps(picture.height, height, scale);
        let mut bgra = Vec::with_capacity(len);
        let mut line = vec![0_u32; 3 * picture.width as usize];
        for row in &rows {
            sum_rows(picture, row, &mut line);
            for column in &columns {
                let channel = |c| sum_columns(&line, column, c);
                bgra.extend_from_slice(&[channel(0), channel(1), channel(2), 0xFF]);
            }
        }
        Ok(FittedPicture {
            size,
            bgra: bgra.into(),
        })
    }

    pub(crate) fn size(&self) -> FrameSize {
        self.size
    }

    pub(crate) fn bgra(&self) -> &[u8] {
        &self.bgra
    }
}

/// Prints the size only.
impl fmt::Debug for FittedPicture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FittedPicture")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

fn byte_len(size: FrameSize) -> Option<usize> {
    usize::try_from(size.width())
        .ok()?
        .checked_mul(usize::try_from(size.height()).ok()?)?
        .checked_mul(4)
}

/// One weight in [`ONE`]ths.
pub(crate) const ONE: u32 = 1 << 16;

/// The source pixels one output pixel is made of along one axis: from
/// `first` on, one weight each, the weights summing to [`ONE`].
pub(crate) struct Tap {
    pub(crate) first: usize,
    pub(crate) weights: Vec<u32>,
}

/// Adds the picture's rows under `row`, weighted, into `line` (three
/// channels a pixel, in `ONE`ths of a channel value).
fn sum_rows(picture: &CoverPicture, row: &Tap, line: &mut [u32]) {
    line.fill(0);
    let row_bytes = 4 * picture.width as usize;
    let source_rows = picture.bgra.chunks_exact(row_bytes).skip(row.first);
    for (weight, source) in row.weights.iter().zip(source_rows) {
        for (sums, px) in line
            .as_chunks_mut::<3>()
            .0
            .iter_mut()
            .zip(source.as_chunks::<4>().0)
        {
            for (sum, value) in sums.iter_mut().zip(px) {
                *sum += weight * u32::from(*value);
            }
        }
    }
}

/// Channel `c` of one output pixel: `line`'s pixels under `column`,
/// weighted, rounded to nearest.
fn sum_columns(line: &[u32], column: &Tap, c: usize) -> u8 {
    let pixels = line.as_chunks::<3>().0.iter().skip(column.first);
    let sum = column
        .weights
        .iter()
        .zip(pixels)
        .fold(0_u64, |sum, (w, px)| sum + u64::from(*w) * u64::from(px[c]));
    // Two passes of `ONE`ths: at most 255 << 32, so the shift leaves a byte.
    ((sum + (1 << 31)) >> 32) as u8
}

/// The taps of each of `frame` output pixels along an axis of `source`
/// pixels, at the scale `num / den` (at least `frame / source`, so the
/// output's span fits inside the source, centred).
///
/// Positions are exact integers in units of `1 / (2 num)` source pixel:
/// output pixel `x` spans `[start(x), start(x) + 2 den)` with
/// `start(x) = source num - frame den + 2 x den`, which centres the span
/// of all `frame` pixels in the source.
pub(crate) fn taps(source: u32, frame: u32, (num, den): (u32, u32)) -> Vec<Tap> {
    let (num, den) = (i128::from(num), i128::from(den));
    let offset = i128::from(source) * num - i128::from(frame) * den;
    let last = source as usize - 1;
    (0..i128::from(frame))
        .map(|x| {
            let start = offset + 2 * x * den;
            if num < den {
                area(start, num, den, last)
            } else {
                bilinear(start, num, den, last)
            }
        })
        .collect()
}

/// Reduction: the mean of the source pixels under the output pixel's span,
/// a pixel cut by the span's edge weighted by the part covered.
fn area(start: i128, num: i128, den: i128, last: usize) -> Tap {
    let (unit, len) = (2 * num, 2 * den);
    let end = start + len;
    let first = start / unit;
    let through = (end - 1) / unit;
    // The weight up to `at` units into the span; consecutive differences
    // sum to exactly `ONE`.
    let up_to = |at: i128| (at * i128::from(ONE) + len / 2) / len;
    let weights = (first..=through)
        .map(|i| {
            let low = (i * unit).max(start) - start;
            let high = ((i + 1) * unit).min(end) - start;
            (up_to(high) - up_to(low)) as u32
        })
        .collect();
    Tap {
        first: (first as usize).min(last),
        weights,
    }
}

/// Enlargement: bilinear between the two source pixels whose centres lie
/// on each side of the output pixel's centre, the edge pixel beyond the
/// outer centres.
fn bilinear(start: i128, num: i128, den: i128, last: usize) -> Tap {
    let unit = 2 * num;
    // The output centre, `start + den`, less the first source centre, `num`.
    let from_first_centre = start + den - num;
    if from_first_centre <= 0 {
        return Tap {
            first: 0,
            weights: vec![ONE],
        };
    }
    let before = ((from_first_centre / unit) as usize).min(last);
    let after = (from_first_centre % unit * i128::from(ONE) + num) / unit;
    if before == last || after == 0 {
        return Tap {
            first: before,
            weights: vec![ONE],
        };
    }
    Tap {
        first: before,
        weights: vec![ONE - after as u32, after as u32],
    }
}
