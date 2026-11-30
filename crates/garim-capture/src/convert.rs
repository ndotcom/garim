// SPDX-License-Identifier: GPL-3.0-or-later
//! The camera's picture as a backend describes it, and its one conversion
//! into the working format: 8-bit BGRA at the output size, cropped to fill
//! and centred, never scaled (ADR-0017).
//!
//! Every plane is bounds-checked before a byte is read; a picture that does
//! not hold what its description says is refused with `capture(Other)` and
//! nothing is handed on. YUV goes through the `yuv` crate (ADR-0016), which
//! writes into the slot it is given and allocates nothing.

use garim_core::{CaptureErrorKind, FrameMut, FrameSize, StageError};
use yuv::{
    YuvBiPlanarImage, YuvConversionMode, YuvError, YuvPackedImage, YuvRange, YuvStandardMatrix,
};

/// One plane of a camera picture: its bytes and the distance in bytes from
/// one row's start to the next.
#[derive(Clone, Copy)]
pub struct Plane<'a> {
    /// The plane's bytes; at least `stride * (rows - 1) + row` of them.
    pub bytes: &'a [u8],
    /// Bytes from one row's start to the next, at least one row.
    pub stride: usize,
}

/// Prints the length and stride, never the bytes, which are the camera
/// picture: a `Debug` of a picture in a log line must not log pixels.
impl std::fmt::Debug for Plane<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Plane")
            .field("len", &self.bytes.len())
            .field("stride", &self.stride)
            .finish()
    }
}

/// A camera picture's planes, by layout. Each variant names the
/// four-character codes that map to it; any other code is refused in the
/// backend and never reaches this type.
#[derive(Clone, Copy, Debug)]
pub enum SourcePlanes<'a> {
    /// 4:2:0, a luma plane and an interleaved U, V plane of half the rows
    /// (`420v`, `420f`; Media Foundation NV12).
    Nv12 {
        /// Luma, one byte per pixel.
        y: Plane<'a>,
        /// U, V pairs, one pair per two pixels, one row per two luma rows.
        uv: Plane<'a>,
    },
    /// 4:2:2 packed as U, Y0, V, Y1 (`2vuy`).
    Uyvy(Plane<'a>),
    /// 4:2:2 packed as Y0, U, Y1, V (`yuvs`; Media Foundation YUY2; V4L2
    /// YUYV).
    Yuy2(Plane<'a>),
    /// B, G, R, A bytes (`BGRA`; decoded Motion-JPEG). The A byte is
    /// ignored and written as 0xFF.
    Bgra(Plane<'a>),
}

/// Which layout a [`SourcePlanes`] has, without its bytes. Public only
/// through [`crate::fake`], whose pictures are built by layout.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Layout {
    /// [`SourcePlanes::Nv12`].
    Nv12,
    /// [`SourcePlanes::Uyvy`].
    Uyvy,
    /// [`SourcePlanes::Yuy2`].
    Yuy2,
    /// [`SourcePlanes::Bgra`].
    Bgra,
}

impl SourcePlanes<'_> {
    /// The layout of these planes.
    pub(crate) fn layout(&self) -> Layout {
        match self {
            SourcePlanes::Nv12 { .. } => Layout::Nv12,
            SourcePlanes::Uyvy(_) => Layout::Uyvy,
            SourcePlanes::Yuy2(_) => Layout::Yuy2,
            SourcePlanes::Bgra(_) => Layout::Bgra,
        }
    }
}

/// The range of the picture's YUV values.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColourRange {
    /// Luma 16 to 235, chroma 16 to 240 (video range).
    Limited,
    /// 0 to 255 (`420f`).
    Full,
}

/// The YUV to RGB matrix.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Matrix {
    /// ITU-R BT.601.
    Bt601,
    /// ITU-R BT.709.
    Bt709,
}

/// A camera picture as the backend received it, valid for one `publish`.
#[derive(Clone, Copy, Debug)]
pub struct SourcePicture<'a> {
    /// The picture's size in pixels.
    pub size: FrameSize,
    /// Its planes.
    pub planes: SourcePlanes<'a>,
    /// Its YUV range; ignored for [`SourcePlanes::Bgra`].
    pub range: ColourRange,
    /// Its matrix, from the buffer's attachment. `None` means BT.709 above
    /// 576 lines and BT.601 otherwise, as GStreamer guesses
    /// (`video-info.c`). Ignored for [`SourcePlanes::Bgra`].
    pub matrix: Option<Matrix>,
}

/// Where the output window starts in the source, in pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct CropOffset {
    pub(crate) x: u32,
    pub(crate) y: u32,
}

/// The centred window of `output`'s size inside `source`, or `None` when
/// `source` has no side equal to the output's with the other at least as
/// long, or either size has an odd side. Offsets are even, so 4:2:0 and
/// 4:2:2 chroma stay aligned with luma.
pub(crate) fn centred_crop(source: FrameSize, output: FrameSize) -> Option<CropOffset> {
    let (sw, sh, ow, oh) = (
        source.width(),
        source.height(),
        output.width(),
        output.height(),
    );
    if [sw, sh, ow, oh].iter().any(|side| side % 2 == 1) {
        return None;
    }
    let offset = |s: u32, o: u32| ((s - o) / 2) & !1;
    if sw == ow && sh >= oh {
        Some(CropOffset {
            x: 0,
            y: offset(sh, oh),
        })
    } else if sh == oh && sw >= ow {
        Some(CropOffset {
            x: offset(sw, ow),
            y: 0,
        })
    } else {
        None
    }
}

fn other() -> StageError {
    StageError::capture(CaptureErrorKind::Other)
}

fn to_usize(value: u32) -> Result<usize, StageError> {
    usize::try_from(value).map_err(|_| other())
}

fn to_u32(value: usize) -> Result<u32, StageError> {
    u32::try_from(value).map_err(|_| other())
}

/// Checks that `plane` holds `rows` rows of `row` bytes, then returns its
/// bytes from row `first_row`, byte `skip` onwards. The tail is long enough
/// for the remaining rows of the window, since the window lies inside the
/// source.
fn window<'a>(
    plane: Plane<'a>,
    (row, rows): (usize, usize),
    (skip, first_row): (usize, usize),
) -> Result<&'a [u8], StageError> {
    if plane.stride < row {
        return Err(other());
    }
    let end = plane
        .stride
        .checked_mul(rows.checked_sub(1).ok_or_else(other)?)
        .and_then(|start| start.checked_add(row))
        .ok_or_else(other)?;
    if plane.bytes.len() < end {
        return Err(other());
    }
    let start = plane
        .stride
        .checked_mul(first_row)
        .and_then(|start| start.checked_add(skip))
        .ok_or_else(other)?;
    plane.bytes.get(start..).ok_or_else(other)
}

fn mul(a: usize, b: usize) -> Result<usize, StageError> {
    a.checked_mul(b).ok_or_else(other)
}

/// `len` bytes from row `y` of `bytes`, whose rows are `stride` apart.
fn row_at(bytes: &[u8], stride: usize, y: usize, len: usize) -> Result<&[u8], StageError> {
    let start = stride.checked_mul(y).ok_or_else(other)?;
    let end = start.checked_add(len).ok_or_else(other)?;
    bytes.get(start..end).ok_or_else(other)
}

fn yuv_range(range: ColourRange) -> YuvRange {
    match range {
        ColourRange::Limited => YuvRange::Limited,
        ColourRange::Full => YuvRange::Full,
    }
}

fn yuv_matrix(picture: &SourcePicture<'_>) -> YuvStandardMatrix {
    let matrix = picture.matrix.unwrap_or(if picture.size.height() > 576 {
        Matrix::Bt709
    } else {
        Matrix::Bt601
    });
    match matrix {
        Matrix::Bt601 => YuvStandardMatrix::Bt601,
        Matrix::Bt709 => YuvStandardMatrix::Bt709,
    }
}

/// Converts the centred window of `picture` into `out`, every row of it.
///
/// Fails with `capture(FormatNotOffered)` when the sizes have no centred
/// crop, and with `capture(Other)` when a plane is shorter than its
/// description, a stride is shorter than a row, the arithmetic overflows, or
/// `yuv` refuses. On failure `out` may hold a partial picture; the caller
/// does not hand it on.
pub(crate) fn write_centred(
    picture: &SourcePicture<'_>,
    mut out: FrameMut<'_>,
) -> Result<(), StageError> {
    let crop = centred_crop(picture.size, out.size())
        .ok_or(StageError::capture(CaptureErrorKind::FormatNotOffered))?;
    let source = Geometry {
        width: to_usize(picture.size.width())?,
        height: to_usize(picture.size.height())?,
        x: to_usize(crop.x)?,
        y: to_usize(crop.y)?,
        out_width: to_usize(out.size().width())?,
        out_height: to_usize(out.size().height())?,
    };
    match picture.planes {
        SourcePlanes::Nv12 { y, uv } => write_nv12(picture, y, uv, &source, out.reborrow()),
        SourcePlanes::Uyvy(plane) => {
            write_packed(picture, plane, &source, &mut out, yuv::uyvy422_to_bgra)
        }
        SourcePlanes::Yuy2(plane) => {
            write_packed(picture, plane, &source, &mut out, yuv::yuyv422_to_bgra)
        }
        SourcePlanes::Bgra(plane) => write_bgra(plane, &source, &mut out),
    }
}

/// Source size, crop offset and output size, in pixels as `usize`.
struct Geometry {
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    out_width: usize,
    out_height: usize,
}

fn write_nv12(
    picture: &SourcePicture<'_>,
    y: Plane<'_>,
    uv: Plane<'_>,
    at: &Geometry,
    mut out: FrameMut<'_>,
) -> Result<(), StageError> {
    let luma = window(y, (at.width, at.height), (at.x, at.y))?;
    // One U, V pair per two pixels: a chroma row has as many bytes as a luma
    // row. The crop offset is even, so `x` bytes in starts a whole pair.
    let chroma = window(uv, (at.width, at.height / 2), (at.x, at.y / 2))?;
    let (width, rows) = (at.out_width, at.out_height);
    // `yuv_nv12_to_bgra` (yuv 0.8.21, `yuv_nv12_to_rgbx_impl`) checks only
    // minimum lengths, then walks luma in `chunks_exact(2 * y_stride)`,
    // chroma in `chunks_exact(uv_stride)` and the destination in
    // `chunks_exact_mut(2 * bgra_stride)`, silently skipping what is left
    // over; only an odd last row is taken from the remainders. A window that
    // ends at the plane's last byte (a crop, or a plane of the minimum
    // length) is short of a whole last pair, which would be left unwritten.
    // So every pair but the last goes in one call over slices of exactly
    // that many pairs, and the last two rows go one call each, with exactly
    // one row of luma, chroma and destination and strides equal to those
    // rows: at height 1 everything is a remainder.
    let pairs = rows / 2 - 1;
    if pairs > 0 {
        let luma_bytes = mul(2 * pairs, y.stride)?;
        let (bytes, stride) = out.plane_mut();
        let rest = Nv12Rows {
            y: (luma.get(..luma_bytes).ok_or_else(other)?, y.stride),
            uv: (
                chroma.get(..mul(pairs, uv.stride)?).ok_or_else(other)?,
                uv.stride,
            ),
            width,
            rows: 2 * pairs,
        };
        let dest = bytes.get_mut(..mul(2 * pairs, stride)?).ok_or_else(other)?;
        rest.convert(picture, dest, stride)?;
    }
    for row in rows - 2..rows {
        let last = Nv12Rows {
            y: (row_at(luma, y.stride, row, width)?, width),
            uv: (row_at(chroma, uv.stride, row / 2, width)?, width),
            width,
            rows: 1,
        };
        let dest = out.row_mut(to_u32(row)?).ok_or_else(other)?;
        let stride = dest.len();
        last.convert(picture, dest, stride)?;
    }
    Ok(())
}

/// One `yuv_nv12_to_bgra` call's source: (bytes, stride) of luma and of
/// chroma, and the size converted.
struct Nv12Rows<'a> {
    y: (&'a [u8], usize),
    uv: (&'a [u8], usize),
    width: usize,
    rows: usize,
}

impl Nv12Rows<'_> {
    fn convert(
        &self,
        picture: &SourcePicture<'_>,
        dest: &mut [u8],
        stride: usize,
    ) -> Result<(), StageError> {
        let image = YuvBiPlanarImage {
            y_plane: self.y.0,
            y_stride: to_u32(self.y.1)?,
            uv_plane: self.uv.0,
            uv_stride: to_u32(self.uv.1)?,
            width: to_u32(self.width)?,
            height: to_u32(self.rows)?,
        };
        yuv::yuv_nv12_to_bgra(
            &image,
            dest,
            to_u32(stride)?,
            yuv_range(picture.range),
            yuv_matrix(picture),
            YuvConversionMode::Balanced,
        )
        .map_err(|_| other())
    }
}

type PackedToBgra = fn(
    &YuvPackedImage<'_, u8>,
    &mut [u8],
    u32,
    YuvRange,
    YuvStandardMatrix,
) -> Result<(), YuvError>;

/// Converts row by row. `uyvy422_to_bgra` and `yuyv422_to_bgra` (yuv
/// 0.8.21, `yuy2_to_rgb_impl`) require the packed plane to be exactly
/// `yuy_stride * height` bytes (`check_yuv_packed422`), which a cropped
/// window or a plane with padding is not, and then walk it in
/// `chunks_exact(yuy_stride)` and the destination in
/// `chunks_exact_mut(bgra_stride)`, skipping a rest. Each call therefore
/// gets exactly one output row of source and of destination, each with its
/// stride equal to its length: one whole chunk, nothing left over.
fn write_packed(
    picture: &SourcePicture<'_>,
    plane: Plane<'_>,
    at: &Geometry,
    out: &mut FrameMut<'_>,
    convert: PackedToBgra,
) -> Result<(), StageError> {
    let row = at.width.checked_mul(2).ok_or_else(other)?;
    let out_row = at.out_width.checked_mul(2).ok_or_else(other)?;
    let skip = at.x.checked_mul(2).ok_or_else(other)?;
    let source = window(plane, (row, at.height), (skip, at.y))?;
    let (range, matrix) = (yuv_range(picture.range), yuv_matrix(picture));
    let width = to_u32(at.out_width)?;
    for y in 0..at.out_height {
        let bytes = row_at(source, plane.stride, y, out_row)?;
        let image = YuvPackedImage {
            yuy: bytes,
            yuy_stride: to_u32(out_row)?,
            width,
            height: 1,
        };
        let dest = out.row_mut(to_u32(y)?).ok_or_else(other)?;
        let dest_stride = to_u32(dest.len())?;
        convert(&image, dest, dest_stride, range, matrix).map_err(|_| other())?;
    }
    Ok(())
}

/// Copies row by row with no `yuv` call: each source row is cut to exactly
/// the output row's bytes and the destination is exactly one row.
fn write_bgra(plane: Plane<'_>, at: &Geometry, out: &mut FrameMut<'_>) -> Result<(), StageError> {
    let row = at.width.checked_mul(4).ok_or_else(other)?;
    let out_row = at.out_width.checked_mul(4).ok_or_else(other)?;
    let skip = at.x.checked_mul(4).ok_or_else(other)?;
    let source = window(plane, (row, at.height), (skip, at.y))?;
    for y in 0..at.out_height {
        let bytes = row_at(source, plane.stride, y, out_row)?;
        let dest = out.row_mut(to_u32(y)?).ok_or_else(other)?;
        dest.copy_from_slice(bytes);
        for pixel in dest.as_chunks_mut::<4>().0 {
            pixel[3] = 0xFF;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use garim_core::{FrameBuffer, PixelFormat};
    use proptest::prelude::*;

    fn size(width: u32, height: u32) -> FrameSize {
        FrameSize::new(width, height).unwrap()
    }

    /// Every layout, crossed with no crop, a vertical crop and a horizontal
    /// crop, each with tightly packed planes and with padded strides and
    /// planes of the minimum legal length. The slot starts with alpha 0,
    /// which no conversion writes, so a row left unwritten keeps it. The
    /// width of 64 reaches `yuv`'s SIMD paths as well as its scalar tail.
    #[test]
    fn every_output_row_is_written() {
        use crate::fake::FakePicture;
        let output = size(64, 8);
        for layout in [Layout::Nv12, Layout::Uyvy, Layout::Yuy2, Layout::Bgra] {
            for source in [size(64, 8), size(64, 12), size(96, 8)] {
                for extra in [0, 16] {
                    let picture = FakePicture::marker(layout, source).padded(extra);
                    let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, output).unwrap();
                    write_centred(&picture.picture(), buffer.frame_mut()).unwrap();
                    let frame = buffer.frame(
                        garim_core::CaptureGeneration::next(),
                        0,
                        garim_core::CaptureTime::from_duration(std::time::Duration::ZERO),
                    );
                    let unwritten: Vec<u32> = (0..8)
                        .filter(|y| {
                            frame
                                .row(*y)
                                .unwrap()
                                .as_chunks::<4>()
                                .0
                                .iter()
                                .any(|p| p[3] != 0xFF)
                        })
                        .collect();
                    assert!(
                        unwritten.is_empty(),
                        "{layout:?} {source:?} padding {extra}: rows {unwritten:?} unwritten"
                    );
                }
            }
        }
    }

    #[test]
    fn debug_of_a_picture_prints_no_pixel_bytes() {
        let bytes = [0xD5_u8; 16];
        let plane = Plane {
            bytes: &bytes,
            stride: 8,
        };
        let picture = SourcePicture {
            size: size(2, 2),
            planes: SourcePlanes::Nv12 {
                y: plane,
                uv: plane,
            },
            range: ColourRange::Limited,
            matrix: None,
        };
        let printed = format!(
            "{picture:?} {:?}",
            crate::fake::FakePicture::marker(Layout::Bgra, size(2, 2))
        );
        // 0xD5 is 213; the marker's bytes are 17, 34 and 51.
        for byte in ["213", "17", "34", "51"] {
            assert!(!printed.contains(byte), "{printed}");
        }
    }

    #[test]
    fn crop_of_1280x960_into_1280x720_starts_at_row_120() {
        assert_eq!(
            centred_crop(size(1280, 960), size(1280, 720)),
            Some(CropOffset { x: 0, y: 120 })
        );
        assert_eq!(
            centred_crop(size(1920, 720), size(1280, 720)),
            Some(CropOffset { x: 320, y: 0 })
        );
        assert_eq!(centred_crop(size(1920, 1080), size(1280, 720)), None);
    }

    proptest! {
        #[test]
        fn crop_is_the_requested_size_and_centred(
            a in 1_u32..32, b in 1_u32..32, e in 0_u32..16, odd in 0_u32..8,
            wide in any::<bool>(), related in any::<bool>(),
            free in (1_u32..64, 1_u32..64),
        ) {
            // Half the cases have one side equal and the other no shorter,
            // so the accepting branch is exercised as much as the refusing
            // one; `odd` makes one side odd in three cases of eight.
            let (ow, oh, extra) = (2 * a + u32::from(odd == 1), 2 * b + u32::from(odd == 2), 2 * e + u32::from(odd == 3));
            let (sw, sh) = match (related, wide) {
                (true, true) => (ow + extra, oh),
                (true, false) => (ow, oh + extra),
                (false, _) => free,
            };
            let crop = centred_crop(size(sw, sh), size(ow, oh));
            let even = [sw, sh, ow, oh].iter().all(|side| side % 2 == 0);
            let fits = (sw == ow && sh >= oh) || (sh == oh && sw >= ow);
            prop_assert_eq!(crop.is_some(), even && fits);
            if let Some(CropOffset { x, y }) = crop {
                prop_assert!(x + ow <= sw && y + oh <= sh);
                prop_assert!(x % 2 == 0 && y % 2 == 0);
                prop_assert!((sw - ow - x).abs_diff(x) <= 2);
                prop_assert!((sh - oh - y).abs_diff(y) <= 2);
            }
        }

        #[test]
        fn plane_views_never_exceed_the_buffer(
            layout in 0_usize..4, half_w in 1_u32..8, half_h in 1_u32..8,
            extra_w in 0_u32..3, stride_delta in -3_isize..4, len in 0_usize..400,
        ) {
            let (source, output) = (size(2 * (half_w + extra_w), 2 * half_h), size(2 * half_w, 2 * half_h));
            let bytes = [0x40_u8; 400];
            let bpp = [1, 2, 2, 4][layout];
            let stride = (bpp * source.width() as usize).saturating_add_signed(stride_delta);
            let plane = Plane { bytes: &bytes[..len], stride };
            let planes = match layout {
                0 => SourcePlanes::Nv12 { y: plane, uv: plane },
                1 => SourcePlanes::Uyvy(plane),
                2 => SourcePlanes::Yuy2(plane),
                _ => SourcePlanes::Bgra(plane),
            };
            let picture = SourcePicture { size: source, planes, range: ColourRange::Limited, matrix: None };
            let mut buffer = FrameBuffer::new(PixelFormat::Bgra8, output).unwrap();
            if let Err(error) = write_centred(&picture, buffer.frame_mut()) {
                prop_assert_eq!(error, other());
            }
        }
    }
}
