// SPDX-License-Identifier: GPL-3.0-or-later
//! The V4L2 structures, constants and ioctl requests the backend uses,
//! written by hand from `linux/videodev2.h` (no `bindgen`, ADR-0016).
//!
//! `uoctl` derives each request number from the size of the Rust type, so
//! a wrong layout would silently give a wrong number. Every request
//! number, every struct size and the offset of every field the backend
//! reads or writes is therefore asserted at compile time against the
//! kernel header's values below; a mismatch does not build.
//!
//! The values were printed once by a small C program (not part of the
//! build: `sizeof`, `offsetof` and each `VIDIOC_*` of the header) compiled
//! against Debian trixie's `linux-libc-dev` 6.12.118-1, in
//! `docker run --platform linux/arm64 debian:trixie-slim` and again in
//! `--platform linux/amd64`, with `gcc -O0 probe.c && ./a.out`; the output
//! was identical on aarch64 and x86_64:
//!
//! ```text
//! size v4l2_capability 104      card 16, capabilities 84, device_caps 88
//! size v4l2_fmtdesc 64          index 0, type 4, flags 8, pixelformat 44
//! size v4l2_frmsizeenum 44      index 0, pixel_format 4, type 8, discrete 12
//! size v4l2_frmivalenum 52      index 0, pixel_format 4, width 8, height 12,
//!                               type 16, discrete 20
//! size v4l2_fract 8
//! v4l2_fract                    numerator 0, denominator 4
//! size v4l2_pix_format 48       width 0, height 4, pixelformat 8, field 12,
//!                               bytesperline 16, sizeimage 20, colorspace 24,
//!                               priv 28, flags 32, ycbcr_enc 36,
//!                               quantization 40, xfer_func 44
//! size v4l2_format 208          type 0, fmt 8 (fmt is 200 bytes)
//! size v4l2_captureparm 40      capability 0, capturemode 4, timeperframe 8,
//!                               extendedmode 16, readbuffers 20, reserved 24
//! size v4l2_streamparm 204      type 0, parm 4 (parm is 200 bytes)
//! size v4l2_requestbuffers 20   count 0, type 4, memory 8, capabilities 12,
//!                               flags 16
//! size v4l2_buffer 88           index 0, type 4, bytesused 8, flags 12,
//!                               field 16, timestamp 24 (timeval 16 bytes),
//!                               timecode 40, sequence 56, memory 60,
//!                               m 64 (8 bytes; m.offset 64), length 72,
//!                               reserved2 76, request_fd 80
//! VIDIOC_QUERYCAP 0x80685600  VIDIOC_ENUM_FMT 0xc0405602  VIDIOC_S_FMT 0xc0d05605
//! VIDIOC_REQBUFS 0xc0145608   VIDIOC_QUERYBUF 0xc0585609  VIDIOC_QBUF 0xc058560f
//! VIDIOC_DQBUF 0xc0585611     VIDIOC_STREAMON 0x40045612  VIDIOC_STREAMOFF 0x40045613
//! VIDIOC_G_PARM 0xc0cc5615    VIDIOC_S_PARM 0xc0cc5616
//! VIDIOC_ENUM_FRAMESIZES 0xc02c564a  VIDIOC_ENUM_FRAMEINTERVALS 0xc034564b
//! V4L2_CAP_VIDEO_CAPTURE 0x1  V4L2_CAP_VIDEO_OUTPUT 0x2
//! V4L2_CAP_VIDEO_CAPTURE_MPLANE 0x1000  V4L2_CAP_META_CAPTURE 0x800000
//! V4L2_CAP_STREAMING 0x4000000  V4L2_CAP_DEVICE_CAPS 0x80000000
//! V4L2_CAP_TIMEPERFRAME 0x1000  V4L2_BUF_TYPE_VIDEO_CAPTURE 1  V4L2_MEMORY_MMAP 1
//! V4L2_FRMSIZE_TYPE_DISCRETE 1  V4L2_FRMIVAL_TYPE_DISCRETE 1
//! V4L2_BUF_FLAG_ERROR 0x40  V4L2_FIELD_ANY 0  V4L2_FIELD_NONE 1
//! V4L2_PIX_FMT_YUYV 0x56595559  V4L2_PIX_FMT_MJPEG 0x47504a4d
//! V4L2_COLORSPACE_ DEFAULT 0, SMPTE170M 1, SMPTE240M 2, REC709 3,
//!   470_SYSTEM_M 5, 470_SYSTEM_BG 6, JPEG 7, SRGB 8, OPRGB 9, BT2020 10,
//!   RAW 11, DCI_P3 12
//! V4L2_YCBCR_ENC_ DEFAULT 0, 601 1, 709 2, XV601 3, XV709 4, BT2020 6,
//!   SMPTE240M 8
//! V4L2_QUANTIZATION_ DEFAULT 0, FULL_RANGE 1, LIM_RANGE 2
//! ```
//!
//! The request numbers are those of the generic ioctl encoding, which
//! x86_64 and aarch64 share. Only 64-bit targets build the backend: on
//! 32-bit targets `v4l2_buffer` carries a `timeval` whose size depends on
//! the C library's time64 choice, and these layouts would be wrong.

use std::mem::{offset_of, size_of};

use uoctl::{_IOR, _IOW, _IOWR, Ioctl};

#[cfg(not(target_pointer_width = "64"))]
compile_error!("the V4L2 layouts in `linux/sys.rs` are those of 64-bit Linux only");

/// `V4L2_CAP_VIDEO_CAPTURE`: single-planar capture.
pub(crate) const CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
/// `V4L2_CAP_VIDEO_OUTPUT`: the node also takes frames (a loopback device).
pub(crate) const CAP_VIDEO_OUTPUT: u32 = 0x0000_0002;
/// `V4L2_CAP_VIDEO_CAPTURE_MPLANE`: multi-planar capture.
pub(crate) const CAP_VIDEO_CAPTURE_MPLANE: u32 = 0x0000_1000;
/// `V4L2_CAP_META_CAPTURE`: a metadata node (UVC's second node per camera).
pub(crate) const CAP_META_CAPTURE: u32 = 0x0080_0000;
/// `V4L2_CAP_STREAMING`: the streaming I/O the backend uses.
pub(crate) const CAP_STREAMING: u32 = 0x0400_0000;
/// `V4L2_CAP_DEVICE_CAPS`: `device_caps` is filled in.
pub(crate) const CAP_DEVICE_CAPS: u32 = 0x8000_0000;
/// `V4L2_CAP_TIMEPERFRAME` in `v4l2_captureparm.capability`.
pub(crate) const CAP_TIMEPERFRAME: u32 = 0x1000;

/// `V4L2_BUF_TYPE_VIDEO_CAPTURE`.
pub(crate) const BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
/// `V4L2_MEMORY_MMAP`.
pub(crate) const MEMORY_MMAP: u32 = 1;
/// `V4L2_FRMSIZE_TYPE_DISCRETE`.
pub(crate) const FRMSIZE_TYPE_DISCRETE: u32 = 1;
/// `V4L2_FRMIVAL_TYPE_DISCRETE`.
pub(crate) const FRMIVAL_TYPE_DISCRETE: u32 = 1;
/// `V4L2_BUF_FLAG_ERROR`: the frame is damaged; requeue it.
pub(crate) const BUF_FLAG_ERROR: u32 = 0x40;
/// `V4L2_FIELD_ANY`.
pub(crate) const FIELD_ANY: u32 = 0;
/// `V4L2_FIELD_NONE`: progressive.
pub(crate) const FIELD_NONE: u32 = 1;

/// `V4L2_PIX_FMT_YUYV` (`v4l2_fourcc('Y','U','Y','V')`).
pub(crate) const PIX_FMT_YUYV: u32 = u32::from_le_bytes(*b"YUYV");
/// `V4L2_PIX_FMT_MJPEG` (`v4l2_fourcc('M','J','P','G')`).
pub(crate) const PIX_FMT_MJPEG: u32 = u32::from_le_bytes(*b"MJPG");

/// `enum v4l2_colorspace` values the colour mapping reads.
pub(crate) const COLORSPACE_DEFAULT: u32 = 0;
pub(crate) const COLORSPACE_SMPTE170M: u32 = 1;
pub(crate) const COLORSPACE_SMPTE240M: u32 = 2;
pub(crate) const COLORSPACE_REC709: u32 = 3;
pub(crate) const COLORSPACE_470_SYSTEM_M: u32 = 5;
pub(crate) const COLORSPACE_470_SYSTEM_BG: u32 = 6;
pub(crate) const COLORSPACE_JPEG: u32 = 7;
pub(crate) const COLORSPACE_SRGB: u32 = 8;
pub(crate) const COLORSPACE_OPRGB: u32 = 9;
pub(crate) const COLORSPACE_BT2020: u32 = 10;
pub(crate) const COLORSPACE_RAW: u32 = 11;
pub(crate) const COLORSPACE_DCI_P3: u32 = 12;

/// `enum v4l2_ycbcr_encoding` values the colour mapping reads.
pub(crate) const YCBCR_ENC_DEFAULT: u32 = 0;
pub(crate) const YCBCR_ENC_601: u32 = 1;
pub(crate) const YCBCR_ENC_709: u32 = 2;
pub(crate) const YCBCR_ENC_XV601: u32 = 3;
pub(crate) const YCBCR_ENC_XV709: u32 = 4;
pub(crate) const YCBCR_ENC_BT2020: u32 = 6;
pub(crate) const YCBCR_ENC_SMPTE240M: u32 = 8;

/// `enum v4l2_quantization`.
pub(crate) const QUANTIZATION_DEFAULT: u32 = 0;
pub(crate) const QUANTIZATION_FULL_RANGE: u32 = 1;
pub(crate) const QUANTIZATION_LIM_RANGE: u32 = 2;

/// `struct v4l2_capability`. Its `Debug` leaves out `card` and `bus_info`,
/// which name the user's device and where it is plugged in.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Capability {
    pub(crate) driver: [u8; 16],
    pub(crate) card: [u8; 32],
    pub(crate) bus_info: [u8; 32],
    pub(crate) version: u32,
    pub(crate) capabilities: u32,
    pub(crate) device_caps: u32,
    pub(crate) reserved: [u32; 3],
}

impl std::fmt::Debug for Capability {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Capability")
            .field("capabilities", &self.capabilities)
            .field("device_caps", &self.device_caps)
            .finish_non_exhaustive()
    }
}

/// `struct v4l2_fmtdesc`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct FmtDesc {
    pub(crate) index: u32,
    pub(crate) type_: u32,
    pub(crate) flags: u32,
    pub(crate) description: [u8; 32],
    pub(crate) pixelformat: u32,
    pub(crate) mbus_code: u32,
    pub(crate) reserved: [u32; 3],
}

/// `struct v4l2_frmsizeenum`. The union's discrete member is spelled out;
/// the stepwise member (six `u32`) shares its bytes with `discrete` and
/// `stepwise_rest`, which the backend never reads (stepwise sizes are not
/// offered).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct FrmSizeEnum {
    pub(crate) index: u32,
    pub(crate) pixel_format: u32,
    pub(crate) type_: u32,
    /// `discrete.width`, `discrete.height`.
    pub(crate) discrete: [u32; 2],
    pub(crate) stepwise_rest: [u32; 4],
    pub(crate) reserved: [u32; 2],
}

/// `struct v4l2_fract`.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Fract {
    pub(crate) numerator: u32,
    pub(crate) denominator: u32,
}

/// `struct v4l2_frmivalenum`, with the union's discrete member spelled out
/// as for [`FrmSizeEnum`].
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct FrmIvalEnum {
    pub(crate) index: u32,
    pub(crate) pixel_format: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) type_: u32,
    pub(crate) discrete: Fract,
    pub(crate) stepwise_rest: [Fract; 2],
    pub(crate) reserved: [u32; 2],
}

/// `struct v4l2_pix_format`; `ycbcr_enc` shares its union with `hsv_enc`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct PixFormat {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixelformat: u32,
    pub(crate) field: u32,
    pub(crate) bytesperline: u32,
    pub(crate) sizeimage: u32,
    pub(crate) colorspace: u32,
    pub(crate) priv_: u32,
    pub(crate) flags: u32,
    pub(crate) ycbcr_enc: u32,
    pub(crate) quantization: u32,
    pub(crate) xfer_func: u32,
}

/// `struct v4l2_format` with its union's `pix` member. The union holds a
/// pointer (in `v4l2_window`), hence its 8-byte alignment and offset.
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Format {
    pub(crate) type_: u32,
    pub(crate) padding: u32,
    pub(crate) pix: PixFormat,
    pub(crate) rest: [u8; 200 - size_of::<PixFormat>()],
}

/// `struct v4l2_captureparm`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct CaptureParm {
    pub(crate) capability: u32,
    pub(crate) capturemode: u32,
    pub(crate) timeperframe: Fract,
    pub(crate) extendedmode: u32,
    pub(crate) readbuffers: u32,
    pub(crate) reserved: [u32; 4],
}

/// `struct v4l2_streamparm` with its union's `capture` member.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct StreamParm {
    pub(crate) type_: u32,
    pub(crate) capture: CaptureParm,
    pub(crate) rest: [u8; 200 - size_of::<CaptureParm>()],
}

/// `struct v4l2_requestbuffers`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct RequestBuffers {
    pub(crate) count: u32,
    pub(crate) type_: u32,
    pub(crate) memory: u32,
    pub(crate) capabilities: u32,
    pub(crate) flags: u8,
    pub(crate) reserved: [u8; 3],
}

/// `union m` of `struct v4l2_buffer` with its `offset` member, at the
/// union's start on either byte order; the union is 8 bytes (it holds an
/// `unsigned long` and a pointer).
#[repr(C, align(8))]
#[derive(Clone, Copy, Debug)]
pub(crate) struct BufferM {
    pub(crate) offset: u32,
    pub(crate) rest: u32,
}

/// `struct v4l2_buffer` on 64-bit Linux (`timeval` of two `long`s).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Buffer {
    pub(crate) index: u32,
    pub(crate) type_: u32,
    pub(crate) bytesused: u32,
    pub(crate) flags: u32,
    pub(crate) field: u32,
    /// `timestamp`: `tv_sec`, `tv_usec`.
    pub(crate) timestamp: [i64; 2],
    /// `struct v4l2_timecode`, never read.
    pub(crate) timecode: [u32; 4],
    pub(crate) sequence: u32,
    pub(crate) memory: u32,
    pub(crate) m: BufferM,
    pub(crate) length: u32,
    pub(crate) reserved2: u32,
    pub(crate) request_fd: i32,
}

/// The all-zero value of a V4L2 structure, which the kernel's headers
/// document as the way to clear `reserved` fields before a call.
pub(crate) trait Zeroed: Sized {
    fn zeroed() -> Self;
}

macro_rules! zeroed {
    ($($ty:ident { $($field:ident: $value:expr),* $(,)? })*) => {$(
        impl Zeroed for $ty {
            fn zeroed() -> Self {
                $ty { $($field: $value),* }
            }
        }
    )*};
}

const FRACT_ZERO: Fract = Fract {
    numerator: 0,
    denominator: 0,
};

zeroed! {
    Capability { driver: [0; 16], card: [0; 32], bus_info: [0; 32], version: 0,
        capabilities: 0, device_caps: 0, reserved: [0; 3] }
    FmtDesc { index: 0, type_: 0, flags: 0, description: [0; 32], pixelformat: 0,
        mbus_code: 0, reserved: [0; 3] }
    FrmSizeEnum { index: 0, pixel_format: 0, type_: 0, discrete: [0; 2],
        stepwise_rest: [0; 4], reserved: [0; 2] }
    FrmIvalEnum { index: 0, pixel_format: 0, width: 0, height: 0, type_: 0,
        discrete: FRACT_ZERO, stepwise_rest: [FRACT_ZERO; 2], reserved: [0; 2] }
    PixFormat { width: 0, height: 0, pixelformat: 0, field: 0, bytesperline: 0,
        sizeimage: 0, colorspace: 0, priv_: 0, flags: 0, ycbcr_enc: 0,
        quantization: 0, xfer_func: 0 }
    Format { type_: 0, padding: 0, pix: PixFormat::zeroed(),
        rest: [0; 200 - size_of::<PixFormat>()] }
    CaptureParm { capability: 0, capturemode: 0, timeperframe: FRACT_ZERO,
        extendedmode: 0, readbuffers: 0, reserved: [0; 4] }
    StreamParm { type_: 0, capture: CaptureParm::zeroed(),
        rest: [0; 200 - size_of::<CaptureParm>()] }
    RequestBuffers { count: 0, type_: 0, memory: 0, capabilities: 0, flags: 0,
        reserved: [0; 3] }
    Buffer { index: 0, type_: 0, bytesused: 0, flags: 0, field: 0, timestamp: [0; 2],
        timecode: [0; 4], sequence: 0, memory: 0, m: BufferM { offset: 0, rest: 0 },
        length: 0, reserved2: 0, request_fd: 0 }
}

pub(crate) const VIDIOC_QUERYCAP: Ioctl<*mut Capability> = _IOR(b'V', 0);
pub(crate) const VIDIOC_ENUM_FMT: Ioctl<*mut FmtDesc> = _IOWR(b'V', 2);
pub(crate) const VIDIOC_S_FMT: Ioctl<*mut Format> = _IOWR(b'V', 5);
pub(crate) const VIDIOC_REQBUFS: Ioctl<*mut RequestBuffers> = _IOWR(b'V', 8);
pub(crate) const VIDIOC_QUERYBUF: Ioctl<*mut Buffer> = _IOWR(b'V', 9);
pub(crate) const VIDIOC_QBUF: Ioctl<*mut Buffer> = _IOWR(b'V', 15);
pub(crate) const VIDIOC_DQBUF: Ioctl<*mut Buffer> = _IOWR(b'V', 17);
pub(crate) const VIDIOC_STREAMON: Ioctl<*const i32> = _IOW(b'V', 18);
pub(crate) const VIDIOC_STREAMOFF: Ioctl<*const i32> = _IOW(b'V', 19);
pub(crate) const VIDIOC_G_PARM: Ioctl<*mut StreamParm> = _IOWR(b'V', 21);
pub(crate) const VIDIOC_S_PARM: Ioctl<*mut StreamParm> = _IOWR(b'V', 22);
pub(crate) const VIDIOC_ENUM_FRAMESIZES: Ioctl<*mut FrmSizeEnum> = _IOWR(b'V', 74);
pub(crate) const VIDIOC_ENUM_FRAMEINTERVALS: Ioctl<*mut FrmIvalEnum> = _IOWR(b'V', 75);

// The request numbers, sizes and offsets of `linux-libc-dev` 6.12.118-1
// (the module comment); this block is the check, and a mismatch does not
// build.
const _: () = {
    assert!(offset_of!(Fract, numerator) == 0);
    assert!(offset_of!(Fract, denominator) == 4);
    assert!(offset_of!(PixFormat, priv_) == 28);
    assert!(offset_of!(PixFormat, flags) == 32);
    assert!(offset_of!(PixFormat, xfer_func) == 44);
    assert!(offset_of!(CaptureParm, capturemode) == 4);
    assert!(offset_of!(CaptureParm, extendedmode) == 16);
    assert!(offset_of!(CaptureParm, readbuffers) == 20);
    assert!(offset_of!(CaptureParm, reserved) == 24);
    assert!(offset_of!(StreamParm, rest) == 4 + size_of::<CaptureParm>());
    assert!(offset_of!(RequestBuffers, capabilities) == 12);
    assert!(offset_of!(RequestBuffers, flags) == 16);
    assert!(offset_of!(Buffer, field) == 16);
    assert!(offset_of!(Buffer, timestamp) == 24);
    assert!(size_of::<[i64; 2]>() == 16);
    assert!(offset_of!(Buffer, timecode) == 40);
    assert!(offset_of!(Buffer, sequence) == 56);
    assert!(size_of::<BufferM>() == 8);
    assert!(offset_of!(Buffer, m) + offset_of!(BufferM, offset) == 64);
    assert!(offset_of!(Buffer, reserved2) == 76);
    assert!(offset_of!(Buffer, request_fd) == 80);

    assert!(VIDIOC_QUERYCAP.request() == 0x8068_5600);
    assert!(VIDIOC_ENUM_FMT.request() == 0xc040_5602);
    assert!(VIDIOC_S_FMT.request() == 0xc0d0_5605);
    assert!(VIDIOC_REQBUFS.request() == 0xc014_5608);
    assert!(VIDIOC_QUERYBUF.request() == 0xc058_5609);
    assert!(VIDIOC_QBUF.request() == 0xc058_560f);
    assert!(VIDIOC_DQBUF.request() == 0xc058_5611);
    assert!(VIDIOC_STREAMON.request() == 0x4004_5612);
    assert!(VIDIOC_STREAMOFF.request() == 0x4004_5613);
    assert!(VIDIOC_G_PARM.request() == 0xc0cc_5615);
    assert!(VIDIOC_S_PARM.request() == 0xc0cc_5616);
    assert!(VIDIOC_ENUM_FRAMESIZES.request() == 0xc02c_564a);
    assert!(VIDIOC_ENUM_FRAMEINTERVALS.request() == 0xc034_564b);

    assert!(size_of::<Capability>() == 104);
    assert!(offset_of!(Capability, card) == 16);
    assert!(offset_of!(Capability, capabilities) == 84);
    assert!(offset_of!(Capability, device_caps) == 88);

    assert!(size_of::<FmtDesc>() == 64);
    assert!(offset_of!(FmtDesc, index) == 0);
    assert!(offset_of!(FmtDesc, type_) == 4);
    assert!(offset_of!(FmtDesc, flags) == 8);
    assert!(offset_of!(FmtDesc, pixelformat) == 44);

    assert!(size_of::<FrmSizeEnum>() == 44);
    assert!(offset_of!(FrmSizeEnum, index) == 0);
    assert!(offset_of!(FrmSizeEnum, pixel_format) == 4);
    assert!(offset_of!(FrmSizeEnum, type_) == 8);
    assert!(offset_of!(FrmSizeEnum, discrete) == 12);

    assert!(size_of::<Fract>() == 8);
    assert!(size_of::<FrmIvalEnum>() == 52);
    assert!(offset_of!(FrmIvalEnum, index) == 0);
    assert!(offset_of!(FrmIvalEnum, pixel_format) == 4);
    assert!(offset_of!(FrmIvalEnum, width) == 8);
    assert!(offset_of!(FrmIvalEnum, height) == 12);
    assert!(offset_of!(FrmIvalEnum, type_) == 16);
    assert!(offset_of!(FrmIvalEnum, discrete) == 20);

    assert!(size_of::<PixFormat>() == 48);
    assert!(offset_of!(PixFormat, width) == 0);
    assert!(offset_of!(PixFormat, height) == 4);
    assert!(offset_of!(PixFormat, pixelformat) == 8);
    assert!(offset_of!(PixFormat, field) == 12);
    assert!(offset_of!(PixFormat, bytesperline) == 16);
    assert!(offset_of!(PixFormat, sizeimage) == 20);
    assert!(offset_of!(PixFormat, colorspace) == 24);
    assert!(offset_of!(PixFormat, ycbcr_enc) == 36);
    assert!(offset_of!(PixFormat, quantization) == 40);

    assert!(size_of::<Format>() == 208);
    assert!(offset_of!(Format, type_) == 0);
    assert!(offset_of!(Format, pix) == 8);

    assert!(size_of::<CaptureParm>() == 40);
    assert!(offset_of!(CaptureParm, capability) == 0);
    assert!(offset_of!(CaptureParm, timeperframe) == 8);
    assert!(size_of::<StreamParm>() == 204);
    assert!(offset_of!(StreamParm, type_) == 0);
    assert!(offset_of!(StreamParm, capture) == 4);

    assert!(size_of::<RequestBuffers>() == 20);
    assert!(offset_of!(RequestBuffers, count) == 0);
    assert!(offset_of!(RequestBuffers, type_) == 4);
    assert!(offset_of!(RequestBuffers, memory) == 8);

    assert!(size_of::<Buffer>() == 88);
    assert!(offset_of!(Buffer, index) == 0);
    assert!(offset_of!(Buffer, type_) == 4);
    assert!(offset_of!(Buffer, bytesused) == 8);
    assert!(offset_of!(Buffer, flags) == 12);
    assert!(offset_of!(Buffer, memory) == 60);
    assert!(offset_of!(Buffer, m) == 64);
    assert!(offset_of!(Buffer, length) == 72);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_debug_shows_neither_card_nor_bus() {
        let mut capability = Capability::zeroed();
        capability.card[..6].copy_from_slice(b"Webcam");
        capability.bus_info[..7].copy_from_slice(b"usb-0:1");
        let shown = format!("{capability:?}");
        assert!(
            !shown.contains("Webcam") && !shown.contains("usb"),
            "{shown}"
        );
        assert!(!shown.contains("87") && !shown.contains("card") && !shown.contains("bus"));
    }
}
