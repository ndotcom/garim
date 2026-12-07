// SPDX-License-Identifier: GPL-3.0-or-later
//! Reading a Media Foundation media type into the layout the frame path
//! reads samples by. Only the two uncompressed layouts the backend asks
//! the Source Reader for (ADR-0016): Motion-JPEG is always decoded to one
//! of them before a sample arrives.

use ::windows::Win32::Media::MediaFoundation::{
    IMFMediaType, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_SUBTYPE, MF_MT_VIDEO_NOMINAL_RANGE,
    MF_MT_YUV_MATRIX, MFNominalRange_0_255, MFVideoFormat_NV12, MFVideoFormat_YUY2,
    MFVideoTransferMatrix, MFVideoTransferMatrix_BT601, MFVideoTransferMatrix_BT709,
};
use garim_core::FrameSize;

use super::available::Ready;
use crate::convert::{ColourRange, Matrix};

/// How a sample's bytes are packed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Packing {
    /// `MFVideoFormat_NV12`: a Y plane, then interleaved UV at half height.
    Nv12,
    /// `MFVideoFormat_YUY2`: packed 4:2:2, Y0 U Y1 V.
    Yuy2,
}

impl Packing {
    /// The packing's four-character code, as `Diagnostics` reports codes.
    pub(crate) fn code(self) -> [u8; 4] {
        match self {
            Packing::Nv12 => *b"NV12",
            Packing::Yuy2 => *b"YUY2",
        }
    }
}

/// What the frame path needs to read a sample of the current type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct SampleLayout {
    pub(crate) packing: Packing,
    /// The picture's size; `sample_layout` gives only even sides, and the
    /// frame path checks again.
    pub(crate) size: FrameSize,
    /// `MF_MT_DEFAULT_STRIDE`, signed as Microsoft's "Image Stride" page
    /// says (negative is bottom-up), when the type has it.
    pub(crate) stride: Option<i32>,
    /// `MF_MT_VIDEO_NOMINAL_RANGE`, read by [`range_of`].
    pub(crate) range: ColourRange,
    /// `MF_MT_YUV_MATRIX`, read by [`matrix_of`]; `None` takes the
    /// conversion's height rule (`convert.rs`).
    pub(crate) matrix: Option<Matrix>,
}

/// The layout of `media_type`, or `None` when its subtype is neither NV12
/// nor YUY2, or its `MF_MT_FRAME_SIZE` is missing, zero or odd.
pub(crate) fn sample_layout(_: Ready, media_type: &IMFMediaType) -> Option<SampleLayout> {
    // SAFETY (all three reads): `media_type` is a live interface the caller
    // holds; each key is a static GUID read as the type its attribute has.
    let subtype = unsafe { media_type.GetGUID(&MF_MT_SUBTYPE) }.ok()?;
    let packing = if subtype == MFVideoFormat_NV12 {
        Packing::Nv12
    } else if subtype == MFVideoFormat_YUY2 {
        Packing::Yuy2
    } else {
        return None;
    };
    // SAFETY: as above.
    let packed = unsafe { media_type.GetUINT64(&MF_MT_FRAME_SIZE) }.ok()?;
    // Width in the high 32 bits, height in the low (`MFGetAttributeSize`).
    let width = u32::try_from(packed >> 32).ok()?;
    let height = u32::try_from(packed & u64::from(u32::MAX)).ok()?;
    if width % 2 == 1 || height % 2 == 1 {
        return None;
    }
    let size = FrameSize::new(width, height).ok()?;
    // SAFETY: as above.
    let stride = unsafe { media_type.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
        .ok()
        .map(u32::cast_signed);
    // SAFETY: as above.
    let range = unsafe { media_type.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE) }.ok();
    // SAFETY: as above.
    let matrix = unsafe { media_type.GetUINT32(&MF_MT_YUV_MATRIX) }.ok();
    Some(SampleLayout {
        packing,
        size,
        stride,
        range: range_of(range),
        matrix: matrix_of(matrix),
    })
}

/// The range an `MF_MT_VIDEO_NOMINAL_RANGE` value (`MFNominalRange`)
/// names. Only `0_255` (`Normal`) is full range. `16_235` (`Wide`) is
/// limited; `48_208` and `64_127` have no conversion here and are read as
/// limited, as Chromium maps both (`media/base/win/color_space_util_win.cc`,
/// `MFRangeToColorSpace`, at f7039551). A missing attribute or `Unknown` is
/// limited too: Microsoft says 0-255 "should not be used for YUV data"
/// (`DXVA2_NominalRange`, which `MFNominalRange` refers to), its H.264
/// encoder "shall treat MFNominalRange_Unknown as MFNominalRange_16_235"
/// (`MF_MT_VIDEO_NOMINAL_RANGE`), Chromium falls back to limited when no
/// colour field is given (`VideoColorSpace::GuessGfxColorSpace`,
/// `media/base/video_color_space.cc`), and Qt converts anything but
/// `ColorRange_Full` as video range (`qvideotexturehelper.cpp`,
/// `colorConversionMatrix`, after `colorRangeFromNominalRange` returns
/// `ColorRange_Unknown`). macOS reads the same from the pixel format code
/// (`macos/choose.rs`, `layout_for_code`).
pub(crate) fn range_of(value: Option<u32>) -> ColourRange {
    let named = value.and_then(|value| i32::try_from(value).ok());
    if named == Some(MFNominalRange_0_255.0) {
        ColourRange::Full
    } else {
        ColourRange::Limited
    }
}

/// The matrix an `MF_MT_YUV_MATRIX` value (`MFVideoTransferMatrix`)
/// names: BT.709 or BT.601. Every other value, a missing attribute and
/// `Unknown` give `None`, which the conversion reads by the height rule
/// (BT.709 above 576 lines, BT.601 otherwise).
// A camera that states no matrix, or `Unknown`, keeps Garim's own height
// rule (`None`; `convert.rs`), which the crate applies on every backend
// when a device states nothing. It agrees with Microsoft's
// `DXVA2_VideoTransferMatrix` page (`Unknown`: BT.601 for standard
// definition, BT.709 above 576 lines), which the `MFVideoTransferMatrix`
// page refers to, and with Qt (`qvideotexturehelper.cpp`,
// `colorConversionMatrix`). The other reading, BT.709 always (Microsoft's
// `MFVideoTransferMatrix_Unknown`: "Treat as MFVideoTransferMatrix_BT709";
// Chromium's `GuessGfxColorSpace`, `media/base/video_color_space.cc`),
// differs only for cameras of 576 lines or fewer that state nothing.
// ADR-0017 lists the disagreement.
// Values 3 to 12 (SMPTE 240M, BT.2020, identity and the rest) have no
// conversion here and fall to the same rule. They are not counted: the
// result is a colour error only, never a frame shown that should not be,
// and webcams state BT.601 or BT.709.
pub(crate) fn matrix_of(value: Option<u32>) -> Option<Matrix> {
    let named = value.and_then(|value| i32::try_from(value).ok())?;
    let is = |known: MFVideoTransferMatrix| named == known.0;
    if is(MFVideoTransferMatrix_BT709) {
        Some(Matrix::Bt709)
    } else if is(MFVideoTransferMatrix_BT601) {
        Some(Matrix::Bt601)
    } else {
        None
    }
}

/// The matrix a picture the Source Reader's video processor scaled is read
/// by: the one the camera's mode states (`stated`, its native type's
/// `MF_MT_YUV_MATRIX`), else BT.709 when the mode has more than 576 lines
/// and BT.601 otherwise.
// The height rule is `convert.rs`'s (`yuv_matrix`, private there), applied
// to the mode's height and not to the scaled picture's: the processor was
// measured to leave chroma untouched, no matrix conversion (Windows 11
// build 26300, ARM64, the software video processor, files as sources), so
// a 480-line mode scaled to 960 lines still carries BT.601 chroma.
pub(crate) fn native_matrix(stated: Option<u32>, native_height: u32) -> Matrix {
    matrix_of(stated).unwrap_or(if native_height > 576 {
        Matrix::Bt709
    } else {
        Matrix::Bt601
    })
}
