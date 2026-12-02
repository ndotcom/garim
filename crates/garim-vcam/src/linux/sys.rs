// SPDX-License-Identifier: GPL-3.0-or-later
//! The V4L2 structures, request numbers and constants the Linux transport
//! uses, and the v4l2loopback module's control and event ids, written by
//! hand (no `bindgen`; ADR-0016's method, which ADR-0022 extends to this
//! crate). Numbers and layouts only: no text of the module or the kernel.
//!
//! `uoctl` derives each request number from the size of the Rust type, so
//! a wrong layout would silently give a wrong number. Every request number,
//! every struct size and the offset of every field this module reads or
//! writes is therefore asserted at compile time below; a mismatch does not
//! build.
//!
//! Where the values come from:
//! - The sizes and offsets of `v4l2_capability`, `v4l2_fmtdesc`,
//!   `v4l2_pix_format`, `v4l2_format`, `v4l2_requestbuffers`,
//!   `v4l2_buffer`, and the request numbers of `QUERYCAP`, `ENUM_FMT`,
//!   `S_FMT`, `REQBUFS`, `QUERYBUF`, `QBUF` and `S_PARM`: the probe recorded
//!   in `garim-capture/src/linux/sys.rs` (a C program compiled against
//!   Debian trixie's `linux-libc-dev` 6.12.118-1, identical on aarch64 and
//!   x86_64).
//! - `v4l2_outputparm`, `v4l2_streamparm`'s output member,
//!   `v4l2_event_subscription`, `v4l2_event`, and the numbers of
//!   `SUBSCRIBE_EVENT` and `DQEVENT`: the same kind of probe, recorded in
//!   `examples/spike_b3.rs`.
//! - `v4l2_control` (two 32-bit fields, 8 bytes), `VIDIOC_G_FMT`
//!   (`_IOWR('V', 4, struct v4l2_format)`), `VIDIOC_S_CTRL`
//!   (`_IOWR('V', 28, struct v4l2_control)`), and `VIDIOC_STREAMON` and
//!   `VIDIOC_DQBUF` (`_IOW('V', 18, int)`, `_IOWR('V', 17, struct
//!   v4l2_buffer)`): `include/uapi/linux/
//!   videodev2.h` at Linux commit 19cc08c1a6a650f8e54c0461ff198be6448f425d,
//!   their numbers worked out with the generic ioctl encoding (direction
//!   bits 3 << 30, size << 16, type << 8, number), which x86_64 and aarch64
//!   share.
//! - The control ids and the usage event's id: v4l2loopback
//!   `v4l2loopback.c` at v0.15.4 (`V4L2LOOPBACK_CID_BASE` and the `CID_*`
//!   defines; `V4L2_EVENT_PRI_CLIENT_USAGE` beside the event functions),
//!   with `V4L2_CID_USER_BASE` (0x00980900) from
//!   `include/uapi/linux/v4l2-controls.h` and `V4L2_EVENT_PRIVATE_START`
//!   (0x08000000) from `videodev2.h`, both at the commit above.
//! - `struct v4l2_loopback_config` and `V4L2LOOPBACK_CTL_ADD`: v4l2loopback
//!   `v4l2loopback.h` at v0.15.4, the request's number worked out with the
//!   same encoding (write bit 1 << 30, size 72 << 16, type `'~'` << 8, 1).
//! - `VIDIOC_G_CTRL` (`_IOWR('V', 27, struct v4l2_control)`): `videodev2.h`
//!   at the Linux commit above, its number worked out with the same
//!   encoding.
//! - The inotify event bits and the 16-byte header of `struct
//!   inotify_event` (`wd`, `mask`, `cookie`, `len`, then the name):
//!   `include/uapi/linux/inotify.h` at the Linux commit above; each bit is
//!   also asserted equal to the `libc` crate's constant.
//!
//! Only 64-bit targets with the generic ioctl encoding (x86_64, aarch64,
//! riscv64 and the like) build this. On 32-bit targets `v4l2_buffer` and
//! `v4l2_event` carry a `timeval`/`timespec` whose size depends on the C
//! library's time64 choice (the `compile_error!` below); on ppc64, mips64
//! and sparc64 the ioctl direction bits are encoded differently, so the
//! request-number assertions below fail the build there.

use std::mem::{offset_of, size_of};

use uoctl::{_IOR, _IOW, _IOWR, Ioctl};

#[cfg(not(target_pointer_width = "64"))]
compile_error!("the V4L2 layouts in `garim-vcam/src/linux/sys.rs` are those of 64-bit Linux only");

/// `V4L2_CAP_VIDEO_CAPTURE`.
pub(super) const CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
/// `V4L2_CAP_VIDEO_OUTPUT`.
pub(super) const CAP_VIDEO_OUTPUT: u32 = 0x0000_0002;
/// `V4L2_BUF_TYPE_VIDEO_CAPTURE`.
pub(super) const BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
/// `V4L2_BUF_TYPE_VIDEO_OUTPUT`.
pub(super) const BUF_TYPE_VIDEO_OUTPUT: u32 = 2;
/// `V4L2_MEMORY_MMAP`.
pub(super) const MEMORY_MMAP: u32 = 1;
/// `V4L2_FIELD_NONE`.
pub(super) const FIELD_NONE: u32 = 1;
/// `V4L2_PIX_FMT_YUYV` (`v4l2_fourcc('Y','U','Y','V')`).
pub(super) const PIX_FMT_YUYV: u32 = u32::from_le_bytes(*b"YUYV");
/// `V4L2_COLORSPACE_SMPTE170M`: BT.601, the encoding the conversion
/// writes (ADR-0022). The granted colourspace is not compared: the module
/// keeps a device's stored format, colourspace included, when width,
/// height and fourcc are unchanged (`vidioc_s_fmt_vid` with the
/// non-strict `pix_format_eq`), and its default is sRGB, whose default
/// Y'CbCr encoding is BT.601 too (`V4L2_MAP_YCBCR_ENC_DEFAULT` maps every
/// colourspace but Rec. 709, DCI-P3, BT.2020 and SMPTE 240M to
/// `V4L2_YCBCR_ENC_601`, and `V4L2_MAP_QUANTIZATION_DEFAULT` gives limited
/// range for Y'CbCr outside JPEG; `videodev2.h` at the commit above).
pub(super) const COLORSPACE_SMPTE170M: u32 = 1;
/// `V4L2_EVENT_SUB_FL_SEND_INITIAL`: the current value at once.
pub(super) const EVENT_SUB_FL_SEND_INITIAL: u32 = 1;
/// `V4L2_EVENT_PRIVATE_START`.
const EVENT_PRIVATE_START: u32 = 0x0800_0000;
/// The module's client-usage event, `V4L2_EVENT_PRI_CLIENT_USAGE`.
pub(super) const USAGE_UPSTREAM: u32 = EVENT_PRIVATE_START + 0x08E0_0000 + 1;
/// The id Ubuntu's package also sends the usage event under,
/// `V4L2_EVENT_PRIVATE_START` itself (ADR-0022, measurement 8: its source
/// defines `V4L2_EVENT_PRI_CLIENT_USAGE_UBUNTU`); upstream refuses a
/// subscription to it with `EINVAL` (`vidioc_subscribe_event`).
pub(super) const USAGE_UBUNTU: u32 = EVENT_PRIVATE_START;
/// `V4L2_CID_USER_BASE`.
const CID_USER_BASE: u32 = 0x0098_0900;
/// `V4L2LOOPBACK_CID_BASE`.
const LOOPBACK_CID_BASE: u32 = CID_USER_BASE | 0xf000;
/// `CID_KEEP_FORMAT`: 1 keeps the format and the frame buffers after the
/// last opener closes.
pub(super) const CID_KEEP_FORMAT: u32 = LOOPBACK_CID_BASE;
/// `CID_SUSTAIN_FRAMERATE`: 1 repeats the last frame at the frame rate.
pub(super) const CID_SUSTAIN_FRAMERATE: u32 = LOOPBACK_CID_BASE + 1;
/// `CID_TIMEOUT`: milliseconds without a write before the image is shown.
pub(super) const CID_TIMEOUT: u32 = LOOPBACK_CID_BASE + 2;
/// `CID_TIMEOUT_IMAGE_IO`: the next opener becomes the image's descriptor.
pub(super) const CID_TIMEOUT_IMAGE_IO: u32 = LOOPBACK_CID_BASE + 3;

/// `IN_ATTRIB`: metadata changed (udev's group and mode).
pub(super) const IN_ATTRIB: u32 = 0x0000_0004;
/// `IN_CLOSE_WRITE`: a file opened for writing was closed.
pub(super) const IN_CLOSE_WRITE: u32 = 0x0000_0008;
/// `IN_CLOSE_NOWRITE`: a file not opened for writing was closed.
pub(super) const IN_CLOSE_NOWRITE: u32 = 0x0000_0010;
/// `IN_CREATE`: an entry was made in a watched directory.
pub(super) const IN_CREATE: u32 = 0x0000_0100;
/// `IN_DELETE`: an entry was removed from a watched directory.
pub(super) const IN_DELETE: u32 = 0x0000_0200;
/// `IN_MOVED_FROM`: an entry was renamed away from a watched directory.
pub(super) const IN_MOVED_FROM: u32 = 0x0000_0040;
/// `IN_MOVED_TO`: an entry was renamed into a watched directory.
pub(super) const IN_MOVED_TO: u32 = 0x0000_0080;
/// `IN_DELETE_SELF`: the watched file itself was removed.
pub(super) const IN_DELETE_SELF: u32 = 0x0000_0400;
/// `IN_MOVE_SELF`: the watched file itself was moved or renamed.
pub(super) const IN_MOVE_SELF: u32 = 0x0000_0800;
/// `IN_Q_OVERFLOW`: events were lost.
pub(super) const IN_Q_OVERFLOW: u32 = 0x0000_4000;
/// `IN_IGNORED`: the kernel dropped the watch.
pub(super) const IN_IGNORED: u32 = 0x0000_8000;

/// `struct v4l2_capability`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Capability {
    pub(super) driver: [u8; 16],
    pub(super) card: [u8; 32],
    pub(super) bus_info: [u8; 32],
    pub(super) version: u32,
    pub(super) capabilities: u32,
    pub(super) device_caps: u32,
    pub(super) reserved: [u32; 3],
}

/// `struct v4l2_fmtdesc`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct FmtDesc {
    pub(super) index: u32,
    pub(super) type_: u32,
    pub(super) flags: u32,
    pub(super) description: [u8; 32],
    pub(super) pixelformat: u32,
    pub(super) mbus_code: u32,
    pub(super) reserved: [u32; 3],
}

/// `struct v4l2_pix_format`; `ycbcr_enc` shares its union with `hsv_enc`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct PixFormat {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) pixelformat: u32,
    pub(super) field: u32,
    pub(super) bytesperline: u32,
    pub(super) sizeimage: u32,
    pub(super) colorspace: u32,
    pub(super) priv_: u32,
    pub(super) flags: u32,
    pub(super) ycbcr_enc: u32,
    pub(super) quantization: u32,
    pub(super) xfer_func: u32,
}

/// `struct v4l2_format` with its union's `pix` member. The union holds a
/// pointer (in `v4l2_window`), hence its 8-byte alignment and offset.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub(super) struct Format {
    pub(super) type_: u32,
    pub(super) padding: u32,
    pub(super) pix: PixFormat,
    pub(super) rest: [u8; 200 - size_of::<PixFormat>()],
}

/// `struct v4l2_fract`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Fract {
    pub(super) numerator: u32,
    pub(super) denominator: u32,
}

/// `struct v4l2_outputparm`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct OutputParm {
    pub(super) capability: u32,
    pub(super) outputmode: u32,
    pub(super) timeperframe: Fract,
    pub(super) extendedmode: u32,
    pub(super) writebuffers: u32,
    pub(super) reserved: [u32; 4],
}

/// `struct v4l2_streamparm` with its union's `output` member.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct StreamParm {
    pub(super) type_: u32,
    pub(super) output: OutputParm,
    pub(super) rest: [u8; 200 - size_of::<OutputParm>()],
}

/// `struct v4l2_control`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Control {
    pub(super) id: u32,
    pub(super) value: i32,
}

/// `struct v4l2_requestbuffers`.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct RequestBuffers {
    pub(super) count: u32,
    pub(super) type_: u32,
    pub(super) memory: u32,
    pub(super) capabilities: u32,
    pub(super) flags: u8,
    pub(super) reserved: [u8; 3],
}

/// `union m` of `struct v4l2_buffer` with its `offset` member at the
/// union's start; the union is 8 bytes (it holds a pointer).
#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub(super) struct BufferM {
    pub(super) offset: u32,
    pub(super) rest: u32,
}

/// `struct v4l2_buffer` on 64-bit Linux (`timeval` of two `long`s).
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Buffer {
    pub(super) index: u32,
    pub(super) type_: u32,
    pub(super) bytesused: u32,
    pub(super) flags: u32,
    pub(super) field: u32,
    pub(super) timestamp: [i64; 2],
    pub(super) timecode: [u32; 4],
    pub(super) sequence: u32,
    pub(super) memory: u32,
    pub(super) m: BufferM,
    pub(super) length: u32,
    pub(super) reserved2: u32,
    pub(super) request_fd: i32,
}

/// `struct v4l2_event_subscription`; `type_` is the event id.
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct EventSubscription {
    pub(super) type_: u32,
    pub(super) id: u32,
    pub(super) flags: u32,
    pub(super) reserved: [u32; 5],
}

/// The 64-byte union of `struct v4l2_event`, read as the module's
/// `struct v4l2_event_client_usage` (one `u32`, `count`, at its start).
#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub(super) struct EventData {
    pub(super) count: u32,
    pub(super) rest: [u32; 15],
}

/// `struct v4l2_event` on 64-bit Linux (`timespec` of two `long`s).
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Event {
    pub(super) type_: u32,
    pub(super) padding: u32,
    pub(super) u: EventData,
    pub(super) pending: u32,
    pub(super) sequence: u32,
    pub(super) timestamp: [i64; 2],
    pub(super) id: u32,
    pub(super) reserved: [u32; 8],
}

impl Capability {
    pub(super) const ZERO: Capability = Capability {
        driver: [0; 16],
        card: [0; 32],
        bus_info: [0; 32],
        version: 0,
        capabilities: 0,
        device_caps: 0,
        reserved: [0; 3],
    };
}

impl FmtDesc {
    pub(super) const ZERO: FmtDesc = FmtDesc {
        index: 0,
        type_: 0,
        flags: 0,
        description: [0; 32],
        pixelformat: 0,
        mbus_code: 0,
        reserved: [0; 3],
    };
}

impl PixFormat {
    pub(super) const ZERO: PixFormat = PixFormat {
        width: 0,
        height: 0,
        pixelformat: 0,
        field: 0,
        bytesperline: 0,
        sizeimage: 0,
        colorspace: 0,
        priv_: 0,
        flags: 0,
        ycbcr_enc: 0,
        quantization: 0,
        xfer_func: 0,
    };
}

impl Format {
    pub(super) const ZERO: Format = Format {
        type_: 0,
        padding: 0,
        pix: PixFormat::ZERO,
        rest: [0; 200 - size_of::<PixFormat>()],
    };
}

impl StreamParm {
    pub(super) const ZERO: StreamParm = StreamParm {
        type_: 0,
        output: OutputParm {
            capability: 0,
            outputmode: 0,
            timeperframe: Fract {
                numerator: 0,
                denominator: 0,
            },
            extendedmode: 0,
            writebuffers: 0,
            reserved: [0; 4],
        },
        rest: [0; 200 - size_of::<OutputParm>()],
    };
}

impl RequestBuffers {
    pub(super) const ZERO: RequestBuffers = RequestBuffers {
        count: 0,
        type_: 0,
        memory: 0,
        capabilities: 0,
        flags: 0,
        reserved: [0; 3],
    };
}

impl Buffer {
    pub(super) const ZERO: Buffer = Buffer {
        index: 0,
        type_: 0,
        bytesused: 0,
        flags: 0,
        field: 0,
        timestamp: [0; 2],
        timecode: [0; 4],
        sequence: 0,
        memory: 0,
        m: BufferM { offset: 0, rest: 0 },
        length: 0,
        reserved2: 0,
        request_fd: 0,
    };
}

impl EventSubscription {
    pub(super) const ZERO: EventSubscription = EventSubscription {
        type_: 0,
        id: 0,
        flags: 0,
        reserved: [0; 5],
    };
}

impl Event {
    pub(super) const ZERO: Event = Event {
        type_: 0,
        padding: 0,
        u: EventData {
            count: 0,
            rest: [0; 15],
        },
        pending: 0,
        sequence: 0,
        timestamp: [0; 2],
        id: 0,
        reserved: [0; 8],
    };
}

/// `struct v4l2_loopback_config` (v4l2loopback `v4l2loopback.h`, the same
/// in v0.15.0 and v0.15.4): ten 32-bit fields and a 32-byte label, 72
/// bytes with no padding.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct LoopbackConfig {
    pub(super) output_nr: i32,
    /// `unused` in the header; `capture_nr` in a build with split devices.
    pub(super) capture_nr: i32,
    pub(super) card_label: [u8; 32],
    pub(super) min_width: u32,
    pub(super) max_width: u32,
    pub(super) min_height: u32,
    pub(super) max_height: u32,
    pub(super) max_buffers: i32,
    pub(super) max_openers: i32,
    pub(super) debug: i32,
    pub(super) announce_all_caps: i32,
}

pub(super) const VIDIOC_QUERYCAP: Ioctl<*mut Capability> = _IOR(b'V', 0);
pub(super) const VIDIOC_ENUM_FMT: Ioctl<*mut FmtDesc> = _IOWR(b'V', 2);
pub(super) const VIDIOC_G_FMT: Ioctl<*mut Format> = _IOWR(b'V', 4);
pub(super) const VIDIOC_S_FMT: Ioctl<*mut Format> = _IOWR(b'V', 5);
pub(super) const VIDIOC_REQBUFS: Ioctl<*mut RequestBuffers> = _IOWR(b'V', 8);
pub(super) const VIDIOC_QUERYBUF: Ioctl<*mut Buffer> = _IOWR(b'V', 9);
pub(super) const VIDIOC_QBUF: Ioctl<*mut Buffer> = _IOWR(b'V', 15);
/// Only the ignored device tests dequeue, as a reader.
#[cfg(test)]
pub(super) const VIDIOC_DQBUF: Ioctl<*mut Buffer> = _IOWR(b'V', 17);
pub(super) const VIDIOC_STREAMON: Ioctl<*const libc::c_int> = _IOW(b'V', 18);
pub(super) const VIDIOC_S_PARM: Ioctl<*mut StreamParm> = _IOWR(b'V', 22);
pub(super) const VIDIOC_G_CTRL: Ioctl<*mut Control> = _IOWR(b'V', 27);
pub(super) const VIDIOC_S_CTRL: Ioctl<*mut Control> = _IOWR(b'V', 28);
pub(super) const VIDIOC_DQEVENT: Ioctl<*mut Event> = _IOR(b'V', 89);
pub(super) const VIDIOC_SUBSCRIBE_EVENT: Ioctl<*const EventSubscription> = _IOW(b'V', 90);
/// `V4L2LOOPBACK_CTL_ADD`, `_IOW('~', 1, struct v4l2_loopback_config)`
/// (`v4l2loopback.h` at v0.15.4), on the control device
/// `/dev/v4l2loopback`; it returns the new device's number.
pub(super) const V4L2LOOPBACK_CTL_ADD: Ioctl<*const LoopbackConfig> = _IOW(b'~', 1);

// The values of the sources in the module comment; a mismatch does not
// build.
const _: () = {
    assert!(size_of::<Capability>() == 104);
    assert!(offset_of!(Capability, card) == 16);
    assert!(offset_of!(Capability, capabilities) == 84);
    assert!(offset_of!(Capability, device_caps) == 88);

    assert!(size_of::<FmtDesc>() == 64);
    assert!(offset_of!(FmtDesc, type_) == 4);
    assert!(offset_of!(FmtDesc, pixelformat) == 44);

    assert!(size_of::<PixFormat>() == 48);
    assert!(offset_of!(PixFormat, pixelformat) == 8);
    assert!(offset_of!(PixFormat, field) == 12);
    assert!(offset_of!(PixFormat, bytesperline) == 16);
    assert!(offset_of!(PixFormat, sizeimage) == 20);
    assert!(offset_of!(PixFormat, colorspace) == 24);
    assert!(offset_of!(PixFormat, xfer_func) == 44);
    assert!(size_of::<Format>() == 208);
    assert!(offset_of!(Format, pix) == 8);

    assert!(size_of::<Fract>() == 8);
    assert!(size_of::<OutputParm>() == 40);
    assert!(offset_of!(OutputParm, timeperframe) == 8);
    assert!(offset_of!(OutputParm, reserved) == 24);
    assert!(size_of::<StreamParm>() == 204);
    assert!(offset_of!(StreamParm, output) == 4);

    assert!(size_of::<Control>() == 8);
    assert!(offset_of!(Control, value) == 4);

    assert!(size_of::<RequestBuffers>() == 20);
    assert!(offset_of!(RequestBuffers, memory) == 8);
    assert!(offset_of!(RequestBuffers, flags) == 16);

    assert!(size_of::<Buffer>() == 88);
    assert!(offset_of!(Buffer, bytesused) == 8);
    assert!(offset_of!(Buffer, timestamp) == 24);
    assert!(offset_of!(Buffer, memory) == 60);
    assert!(offset_of!(Buffer, m) + offset_of!(BufferM, offset) == 64);
    assert!(offset_of!(Buffer, length) == 72);
    assert!(offset_of!(Buffer, request_fd) == 80);

    assert!(size_of::<EventSubscription>() == 32);
    assert!(offset_of!(EventSubscription, flags) == 8);
    assert!(size_of::<EventData>() == 64);
    assert!(size_of::<Event>() == 136);
    assert!(offset_of!(Event, u) == 8);
    assert!(offset_of!(Event, pending) == 72);
    assert!(offset_of!(Event, timestamp) == 80);
    assert!(offset_of!(Event, id) == 96);

    // The size leaves no room for padding, so these offsets and the size
    // pin every byte the module copies.
    assert!(size_of::<LoopbackConfig>() == 72);
    assert!(offset_of!(LoopbackConfig, capture_nr) == 4);
    assert!(offset_of!(LoopbackConfig, card_label) == 8);
    assert!(offset_of!(LoopbackConfig, min_width) == 40);
    assert!(offset_of!(LoopbackConfig, max_width) == 44);
    assert!(offset_of!(LoopbackConfig, min_height) == 48);
    assert!(offset_of!(LoopbackConfig, max_height) == 52);
    assert!(offset_of!(LoopbackConfig, max_buffers) == 56);
    assert!(offset_of!(LoopbackConfig, max_openers) == 60);
    assert!(offset_of!(LoopbackConfig, debug) == 64);
    assert!(offset_of!(LoopbackConfig, announce_all_caps) == 68);

    assert!(VIDIOC_QUERYCAP.request() == 0x8068_5600);
    assert!(VIDIOC_ENUM_FMT.request() == 0xc040_5602);
    assert!(VIDIOC_G_FMT.request() == 0xc0d0_5604);
    assert!(VIDIOC_S_FMT.request() == 0xc0d0_5605);
    assert!(VIDIOC_REQBUFS.request() == 0xc014_5608);
    assert!(VIDIOC_QUERYBUF.request() == 0xc058_5609);
    assert!(VIDIOC_QBUF.request() == 0xc058_560f);
    assert!(VIDIOC_STREAMON.request() == 0x4004_5612);
    assert!(size_of::<libc::c_int>() == 4);
    assert!(VIDIOC_S_PARM.request() == 0xc0cc_5616);
    assert!(VIDIOC_G_CTRL.request() == 0xc008_561b);
    assert!(VIDIOC_S_CTRL.request() == 0xc008_561c);
    assert!(VIDIOC_DQEVENT.request() == 0x8088_5659);
    assert!(VIDIOC_SUBSCRIBE_EVENT.request() == 0x4020_565a);
    assert!(V4L2LOOPBACK_CTL_ADD.request() == 0x4048_7e01);
    #[cfg(test)]
    assert!(VIDIOC_DQBUF.request() == 0xc058_5611);

    assert!(PIX_FMT_YUYV == 0x5659_5559);
    assert!(USAGE_UPSTREAM == 0x10E0_0001);
    assert!(USAGE_UBUNTU == 0x0800_0000);
    assert!(CID_KEEP_FORMAT == 0x0098_f900);
    assert!(CID_SUSTAIN_FRAMERATE == 0x0098_f901);
    assert!(CID_TIMEOUT == 0x0098_f902);
    assert!(CID_TIMEOUT_IMAGE_IO == 0x0098_f903);

    assert!(size_of::<libc::inotify_event>() == 16);
    assert!(offset_of!(libc::inotify_event, mask) == 4);
    assert!(offset_of!(libc::inotify_event, len) == 12);
    assert!(IN_ATTRIB == libc::IN_ATTRIB);
    assert!(IN_CLOSE_WRITE == libc::IN_CLOSE_WRITE);
    assert!(IN_CLOSE_NOWRITE == libc::IN_CLOSE_NOWRITE);
    assert!(IN_CREATE == libc::IN_CREATE);
    assert!(IN_DELETE == libc::IN_DELETE);
    assert!(IN_MOVED_FROM == libc::IN_MOVED_FROM);
    assert!(IN_MOVED_TO == libc::IN_MOVED_TO);
    assert!(IN_DELETE_SELF == libc::IN_DELETE_SELF);
    assert!(IN_MOVE_SELF == libc::IN_MOVE_SELF);
    assert!(IN_Q_OVERFLOW == libc::IN_Q_OVERFLOW);
    assert!(IN_IGNORED == libc::IN_IGNORED);
};
