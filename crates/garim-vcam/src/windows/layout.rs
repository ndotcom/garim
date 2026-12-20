// SPDX-License-Identifier: GPL-3.0-or-later
//! The byte layout of the Windows transport (ADR-0021) and the pure rules
//! over it.
//!
//! Every integer is little-endian, the same bytes for x86, x64 and ARM64
//! readers. The four `#[repr(C)]` structs exist for `cbindgen`, which
//! generates `platform/windows/src/garim_transport.h` from this one file
//! (`platform/windows/scripts/generate_header.sh`), and for the `const`
//! assertions that tie them to the offset constants; the code reads and
//! writes bytes at those offsets with `from_le_bytes`, so no `unsafe` is
//! needed (ADR-0014: the fuzzed codecs have none). This file imports
//! nothing from the crate, so `cbindgen` can read it alone. Its `pub`
//! constants are exactly what the header exports; constants the header
//! must not carry are not `pub`.
//!
//! What the rules read is a copy of the bytes, never a slice of a live
//! mapping another process writes.
//! The readers scan runs about once a second or when a filter sets `Wake`,
//! not per frame, so it has no benchmark; it allocates nothing all the same.
//! With the host scanning about once a second, a dead reader is counted
//! for at most the timeout plus one scan interval. A host that breaks that
//! cadence counts it longer: after back-to-back gaps until its second scan,
//! and with gaps alternating with short intervals without a bound (see
//! `scan_readers`). Either costs camera time only. A process of the user that
//! damages the readers header makes the count unknown for the scan that
//! finds it; the host's reader watch then writes the identity words again.

use std::mem::{offset_of, size_of};
use std::time::Duration;

/// The layout version, the digit in the objects' names. A new layout takes
/// a new version and new names.
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub const LAYOUT_VERSION: u32 = 2_u32;

/// `FramesHeader::magic`: the bytes "GRMF".
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub const FRAMES_MAGIC: u32 = 0x464D5247_u32;
/// Size of `FramesHeader` in bytes, and offset of slot 0.
pub const FRAMES_HEADER_SIZE: u32 = 64_u32;
/// Number of frame slots.
pub const SLOT_COUNT: u32 = 3_u32;
/// Size of one slot in bytes: its header and the pixels.
pub const SLOT_SIZE: u32 = 3686464_u32;
/// Size of `SlotHeader` in bytes, and offset of the pixels in a slot; 64
/// keeps the pixels 64-byte aligned in the mapping.
pub const SLOT_HEADER_SIZE: u32 = 64_u32;
/// Picture width in pixels (ADR-0017).
pub const WIDTH: u32 = 1280_u32;
/// Picture height in pixels, top row first.
pub const HEIGHT: u32 = 720_u32;
/// Bytes per pixel row: four per pixel, no row padding.
pub const ROW_STRIDE: u32 = 5120_u32;
/// `FramesHeader::pixel_format`: BGRA, 8 bits per channel, alpha 0xFF.
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub const PIXEL_FORMAT_BGRA: u32 = 1_u32;
/// `FramesHeader::host_state`: the host is starting.
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub const HOST_STARTING: u32 = 1_u32;
/// `FramesHeader::host_state`: the host publishes frames.
#[cfg_attr(
    not(any(test, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub const HOST_RUNNING: u32 = 2_u32;
/// `FramesHeader::host_state`: the host is leaving in order.
#[cfg_attr(
    not(any(test, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub const HOST_STOPPING: u32 = 3_u32;
/// Size of the `Frames` section in bytes: the header and three slots.
pub const FRAMES_SECTION_SIZE: u64 = 11059456_u64;

/// `ReadersHeader::magic`: the bytes "GRMR".
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub const READERS_MAGIC: u32 = 0x524D5247_u32;
/// Size of `ReadersHeader` in bytes, and offset of record 0.
pub const READERS_HEADER_SIZE: u32 = 32_u32;
/// Number of reader records.
pub const RECORD_COUNT: u32 = 32_u32;
/// Size of one `ReaderRecord` in bytes.
pub const RECORD_SIZE: u32 = 8_u32;
/// Size of the `Readers` section in bytes: the header and the records.
pub const READERS_SECTION_SIZE: u64 = 288_u64;

/// A frame is shown only while its stamp is younger than this (ADR-0011's
/// limit, in milliseconds).
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "read only by the filter, through the generated header"
    )
)]
pub const FRESHNESS_LIMIT_MS: u32 = 333_u32;
/// A reader whose heartbeat has not changed for this long, on the host's
/// clock, is not counted and its record is freed (milliseconds).
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub const READER_TIMEOUT_MS: u32 = 1000_u32;
/// How long a host retries when one of the names exists already, before it
/// tells the user (milliseconds).
#[cfg_attr(
    not(any(test, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub const HOST_RETRY_MS: u32 = 2000_u32;
/// A readers scan more than this after the previous one (milliseconds)
/// follows a gap in which the host itself stood still: it frees nothing.
/// Twice the timeout, so a host whose one-second wait comes back a little
/// late is not taken for a stalled one.
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub const SCAN_GAP_MS: u32 = 2000_u32;
/// While any record is claimed the host's reader watch beats at least this
/// often (milliseconds); at every wake-up of its worker in any case. Nothing
/// depends on the rate: a reader compares the beat for change only
/// (ADR-0021, amendment of 2026-12-02).
#[cfg_attr(
    not(any(test, windows)),
    expect(dead_code, reason = "used by the Windows reader watch")
)]
pub const HOST_BEAT_PERIOD_MS: u32 = 250_u32;
/// A reader that saw no change of the host's beat for more than this, on its
/// own clock, lets go of `Readers` and `Wake` (milliseconds).
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "read only by the filter, through the generated header"
    )
)]
pub const HOST_BEAT_TIMEOUT_MS: u32 = 1000_u32;

/// Offset of `FramesHeader::magic`.
pub const FRAMES_OFFSET_MAGIC: u32 = 0_u32;
/// Offset of `FramesHeader::layout_version`.
pub const FRAMES_OFFSET_LAYOUT_VERSION: u32 = 4_u32;
/// Offset of `FramesHeader::header_size`.
pub const FRAMES_OFFSET_HEADER_SIZE: u32 = 8_u32;
/// Offset of `FramesHeader::slot_count`.
pub const FRAMES_OFFSET_SLOT_COUNT: u32 = 12_u32;
/// Offset of `FramesHeader::slot_size`.
pub const FRAMES_OFFSET_SLOT_SIZE: u32 = 16_u32;
/// Offset of `FramesHeader::slot_header_size`.
pub const FRAMES_OFFSET_SLOT_HEADER_SIZE: u32 = 20_u32;
/// Offset of `FramesHeader::width`.
pub const FRAMES_OFFSET_WIDTH: u32 = 24_u32;
/// Offset of `FramesHeader::height`.
pub const FRAMES_OFFSET_HEIGHT: u32 = 28_u32;
/// Offset of `FramesHeader::row_stride`.
pub const FRAMES_OFFSET_ROW_STRIDE: u32 = 32_u32;
/// Offset of `FramesHeader::pixel_format`.
pub const FRAMES_OFFSET_PIXEL_FORMAT: u32 = 36_u32;
/// Offset of `FramesHeader::host_state`.
pub const FRAMES_OFFSET_HOST_STATE: u32 = 40_u32;
/// Offset of `FramesHeader::published`.
pub const FRAMES_OFFSET_PUBLISHED: u32 = 44_u32;
/// Offset of `FramesHeader::reserved`.
pub const FRAMES_OFFSET_RESERVED: u32 = 48_u32;
/// Offset of `SlotHeader::sequence` in a slot.
pub const SLOT_OFFSET_SEQUENCE: u32 = 0_u32;
/// Offset of `SlotHeader::reserved0` in a slot.
pub const SLOT_OFFSET_RESERVED0: u32 = 4_u32;
/// Offset of `SlotHeader::stamp` in a slot.
pub const SLOT_OFFSET_STAMP: u32 = 8_u32;
/// Offset of `SlotHeader::reserved` in a slot.
pub const SLOT_OFFSET_RESERVED: u32 = 16_u32;
/// Offset of `ReadersHeader::magic`.
pub const READERS_OFFSET_MAGIC: u32 = 0_u32;
/// Offset of `ReadersHeader::layout_version`.
pub const READERS_OFFSET_LAYOUT_VERSION: u32 = 4_u32;
/// Offset of `ReadersHeader::header_size`.
pub const READERS_OFFSET_HEADER_SIZE: u32 = 8_u32;
/// Offset of `ReadersHeader::record_count`.
pub const READERS_OFFSET_RECORD_COUNT: u32 = 12_u32;
/// Offset of `ReadersHeader::record_size`.
pub const READERS_OFFSET_RECORD_SIZE: u32 = 16_u32;
/// Offset of `ReadersHeader::host_beat`.
pub const READERS_OFFSET_HOST_BEAT: u32 = 20_u32;
/// Offset of `ReadersHeader::reserved`.
pub const READERS_OFFSET_RESERVED: u32 = 24_u32;
/// Offset of `ReaderRecord::token` in a record.
pub const RECORD_OFFSET_TOKEN: u32 = 0_u32;
/// Offset of `ReaderRecord::heartbeat` in a record.
pub const RECORD_OFFSET_HEARTBEAT: u32 = 4_u32;

/// The frames section's name; the header repeats it from `cbindgen.toml`,
/// and a test compares the two.
#[cfg_attr(
    not(any(test, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub(crate) const FRAMES_NAME: &str = "Local\\GarimCamera.2.Frames";
/// The readers table's name.
#[cfg_attr(
    not(any(test, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub(crate) const READERS_NAME: &str = "Local\\GarimCamera.2.Readers";
/// The wake event's name.
#[cfg_attr(
    not(any(test, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub(crate) const WAKE_NAME: &str = "Local\\GarimCamera.2.Wake";

/// Garim Camera's CLSID, one for every architecture, in the registry's
/// form; the header repeats it from `cbindgen.toml` for the filter, and a
/// test compares the two. Fixed for good (ADR-0021): applications and the
/// registry know the camera by it. Not part of the layout, so it takes no
/// layout version.
#[cfg_attr(
    not(any(test, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub(crate) const CAMERA_CLSID: &str = "{D75DA6C3-A8AB-4E26-A7D9-52FCAD776E24}";

/// The host's file name, the last component the filter requires of the
/// path it starts (ADR-0012 item 2, ADR-0021 "Starting the host" and
/// "Where the host is"): the name of the `garim-app` crate's binary. The
/// header repeats it and the two directory names below from
/// `cbindgen.toml`, and a test compares them. Not part of the layout.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the filter reads it through the header")
)]
pub(crate) const HOST_FILE_NAME: &str = "garim-app.exe";
/// The installation's directory under Program Files: the filter starts the
/// host only when its own module sits in
/// `<Program Files>\<this>\<FILTERS_DIRECTORY_NAME>`, and starts
/// `<Program Files>\<this>\<HOST_FILE_NAME>` (ADR-0021, "Where the host
/// is"). Setup installs there; a test pins its script to these names.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the filter reads it through the header")
)]
pub(crate) const INSTALL_DIRECTORY_NAME: &str = "Garim";
/// The directory of the filters inside the installation.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the filter reads it through the header")
)]
pub(crate) const FILTERS_DIRECTORY_NAME: &str = "filters";

/// DirectShow's video input device category, `CLSID_VideoInputDeviceCategory`
/// of the Windows SDK's `uuids.h`: the filter registers its instance under
/// it, and applications list cameras from there.
#[cfg_attr(
    not(windows),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub(crate) const VIDEO_INPUT_CATEGORY: &str = "{860BB310-5D01-11D0-BD3B-00A0C911CE86}";

/// The header at offset 0 of `Frames`. `host_state` and `published` are
/// shared while they change and are accessed atomically; the struct itself
/// only declares the layout.
#[repr(C)]
pub struct FramesHeader {
    /// `FRAMES_MAGIC`.
    pub magic: u32,
    /// `LAYOUT_VERSION`.
    pub layout_version: u32,
    /// `FRAMES_HEADER_SIZE`.
    pub header_size: u32,
    /// `SLOT_COUNT`.
    pub slot_count: u32,
    /// `SLOT_SIZE`.
    pub slot_size: u32,
    /// `SLOT_HEADER_SIZE`.
    pub slot_header_size: u32,
    /// `WIDTH`.
    pub width: u32,
    /// `HEIGHT`.
    pub height: u32,
    /// `ROW_STRIDE`.
    pub row_stride: u32,
    /// `PIXEL_FORMAT_BGRA`.
    pub pixel_format: u32,
    /// `HOST_STARTING`, `HOST_RUNNING` or `HOST_STOPPING`.
    pub host_state: u32,
    /// The newest published value, even; its slot is (value / 2) mod 3.
    pub published: u32,
    /// Zero.
    pub reserved: [u32; 4],
}

/// The header at the start of every slot, followed by the pixels.
#[repr(C)]
pub struct SlotHeader {
    /// Odd while the slot is written, then the published value it holds.
    pub sequence: u32,
    /// Zero.
    pub reserved0: u32,
    /// `QueryPerformanceCounter` at publication; written while `sequence`
    /// is odd and read only between the reader's two sequence checks, so it
    /// needs no atomic access.
    pub stamp: u64,
    /// Zero.
    pub reserved: [u32; 12],
}

/// The header at offset 0 of `Readers`.
#[repr(C)]
pub struct ReadersHeader {
    /// `READERS_MAGIC`.
    pub magic: u32,
    /// `LAYOUT_VERSION`.
    pub layout_version: u32,
    /// `READERS_HEADER_SIZE`.
    pub header_size: u32,
    /// `RECORD_COUNT`.
    pub record_count: u32,
    /// `RECORD_SIZE`.
    pub record_size: u32,
    /// The host's beat: counted up, wrapping, at every wake-up of the
    /// host's reader watch while it lives, zero at creation. A reader
    /// compares it for change only, on its own clock; it is not an
    /// identity field and no check looks at its value.
    pub host_beat: u32,
    /// Zero.
    pub reserved: [u32; 2],
}

/// One reader's record; record i starts at `READERS_HEADER_SIZE + i *
/// RECORD_SIZE`.
#[repr(C)]
pub struct ReaderRecord {
    /// The claiming filter's random nonzero token, never derived from a
    /// process id or anything else that names the reader (ADR-0010); 0 when
    /// free.
    pub token: u32,
    /// Counted up by the filter on every tick while it streams.
    pub heartbeat: u32,
}

const _: () = {
    assert!(size_of::<FramesHeader>() == FRAMES_HEADER_SIZE as usize);
    assert!(offset_of!(FramesHeader, magic) == FRAMES_OFFSET_MAGIC as usize);
    assert!(offset_of!(FramesHeader, layout_version) == FRAMES_OFFSET_LAYOUT_VERSION as usize);
    assert!(offset_of!(FramesHeader, header_size) == FRAMES_OFFSET_HEADER_SIZE as usize);
    assert!(offset_of!(FramesHeader, slot_count) == FRAMES_OFFSET_SLOT_COUNT as usize);
    assert!(offset_of!(FramesHeader, slot_size) == FRAMES_OFFSET_SLOT_SIZE as usize);
    assert!(offset_of!(FramesHeader, slot_header_size) == FRAMES_OFFSET_SLOT_HEADER_SIZE as usize);
    assert!(offset_of!(FramesHeader, width) == FRAMES_OFFSET_WIDTH as usize);
    assert!(offset_of!(FramesHeader, height) == FRAMES_OFFSET_HEIGHT as usize);
    assert!(offset_of!(FramesHeader, row_stride) == FRAMES_OFFSET_ROW_STRIDE as usize);
    assert!(offset_of!(FramesHeader, pixel_format) == FRAMES_OFFSET_PIXEL_FORMAT as usize);
    assert!(offset_of!(FramesHeader, host_state) == FRAMES_OFFSET_HOST_STATE as usize);
    assert!(offset_of!(FramesHeader, published) == FRAMES_OFFSET_PUBLISHED as usize);
    assert!(offset_of!(FramesHeader, reserved) == FRAMES_OFFSET_RESERVED as usize);
    assert!(size_of::<SlotHeader>() == SLOT_HEADER_SIZE as usize);
    assert!(offset_of!(SlotHeader, sequence) == SLOT_OFFSET_SEQUENCE as usize);
    assert!(offset_of!(SlotHeader, reserved0) == SLOT_OFFSET_RESERVED0 as usize);
    assert!(offset_of!(SlotHeader, stamp) == SLOT_OFFSET_STAMP as usize);
    assert!(offset_of!(SlotHeader, reserved) == SLOT_OFFSET_RESERVED as usize);
    assert!(size_of::<ReadersHeader>() == READERS_HEADER_SIZE as usize);
    assert!(offset_of!(ReadersHeader, magic) == READERS_OFFSET_MAGIC as usize);
    assert!(offset_of!(ReadersHeader, layout_version) == READERS_OFFSET_LAYOUT_VERSION as usize);
    assert!(offset_of!(ReadersHeader, header_size) == READERS_OFFSET_HEADER_SIZE as usize);
    assert!(offset_of!(ReadersHeader, record_count) == READERS_OFFSET_RECORD_COUNT as usize);
    assert!(offset_of!(ReadersHeader, record_size) == READERS_OFFSET_RECORD_SIZE as usize);
    assert!(offset_of!(ReadersHeader, host_beat) == READERS_OFFSET_HOST_BEAT as usize);
    assert!(offset_of!(ReadersHeader, reserved) == READERS_OFFSET_RESERVED as usize);
    assert!(size_of::<ReaderRecord>() == RECORD_SIZE as usize);
    assert!(offset_of!(ReaderRecord, token) == RECORD_OFFSET_TOKEN as usize);
    assert!(offset_of!(ReaderRecord, heartbeat) == RECORD_OFFSET_HEARTBEAT as usize);
    assert!(ROW_STRIDE == WIDTH * 4);
    assert!(SLOT_SIZE == SLOT_HEADER_SIZE + HEIGHT * ROW_STRIDE);
    assert!(
        FRAMES_SECTION_SIZE == FRAMES_HEADER_SIZE as u64 + SLOT_COUNT as u64 * SLOT_SIZE as u64
    );
    assert!(
        READERS_SECTION_SIZE
            == READERS_HEADER_SIZE as u64 + RECORD_COUNT as u64 * RECORD_SIZE as u64
    );
    // The scan's bit masks have one bit per record.
    assert!(RECORD_COUNT == u32::BITS);
};

/// Which identity field of a header is not what this build expects, or why
/// the bytes cannot hold the header at all. Public only for the fuzz
/// targets (`crate::fuzzing`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub enum HeaderFault {
    /// Fewer bytes than the header's size.
    #[error("the header is shorter than its layout")]
    TooShort,
    /// The magic differs.
    #[error("the magic differs")]
    Magic,
    /// The layout version differs.
    #[error("the layout version differs")]
    LayoutVersion,
    /// The header size differs.
    #[error("the header size differs")]
    HeaderSize,
    /// The slot count differs.
    #[error("the slot count differs")]
    SlotCount,
    /// The slot size differs.
    #[error("the slot size differs")]
    SlotSize,
    /// The slot header size differs.
    #[error("the slot header size differs")]
    SlotHeaderSize,
    /// The width differs.
    #[error("the width differs")]
    Width,
    /// The height differs.
    #[error("the height differs")]
    Height,
    /// The row stride differs.
    #[error("the row stride differs")]
    RowStride,
    /// The pixel format differs.
    #[error("the pixel format differs")]
    PixelFormat,
    /// The section is smaller than the layout needs.
    #[error("the section is smaller than the layout")]
    SectionSize,
    /// The record count differs.
    #[error("the record count differs")]
    RecordCount,
    /// The record size differs.
    #[error("the record size differs")]
    RecordSize,
}

/// The frames header's identity fields in table order, with this build's
/// values: what the writer stores and the check requires.
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
const FRAMES_IDENTITY: [(u32, u32, HeaderFault); 10] = [
    (FRAMES_OFFSET_MAGIC, FRAMES_MAGIC, HeaderFault::Magic),
    (
        FRAMES_OFFSET_LAYOUT_VERSION,
        LAYOUT_VERSION,
        HeaderFault::LayoutVersion,
    ),
    (
        FRAMES_OFFSET_HEADER_SIZE,
        FRAMES_HEADER_SIZE,
        HeaderFault::HeaderSize,
    ),
    (FRAMES_OFFSET_SLOT_COUNT, SLOT_COUNT, HeaderFault::SlotCount),
    (FRAMES_OFFSET_SLOT_SIZE, SLOT_SIZE, HeaderFault::SlotSize),
    (
        FRAMES_OFFSET_SLOT_HEADER_SIZE,
        SLOT_HEADER_SIZE,
        HeaderFault::SlotHeaderSize,
    ),
    (FRAMES_OFFSET_WIDTH, WIDTH, HeaderFault::Width),
    (FRAMES_OFFSET_HEIGHT, HEIGHT, HeaderFault::Height),
    (FRAMES_OFFSET_ROW_STRIDE, ROW_STRIDE, HeaderFault::RowStride),
    (
        FRAMES_OFFSET_PIXEL_FORMAT,
        PIXEL_FORMAT_BGRA,
        HeaderFault::PixelFormat,
    ),
];

/// The readers header's identity fields in table order.
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
const READERS_IDENTITY: [(u32, u32, HeaderFault); 5] = [
    (READERS_OFFSET_MAGIC, READERS_MAGIC, HeaderFault::Magic),
    (
        READERS_OFFSET_LAYOUT_VERSION,
        LAYOUT_VERSION,
        HeaderFault::LayoutVersion,
    ),
    (
        READERS_OFFSET_HEADER_SIZE,
        READERS_HEADER_SIZE,
        HeaderFault::HeaderSize,
    ),
    (
        READERS_OFFSET_RECORD_COUNT,
        RECORD_COUNT,
        HeaderFault::RecordCount,
    ),
    (
        READERS_OFFSET_RECORD_SIZE,
        RECORD_SIZE,
        HeaderFault::RecordSize,
    ),
];

/// The little-endian `u32` at `at`; 0 past the end, which the callers rule
/// out by checking the length first.
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
fn read_u32(bytes: &[u8], at: u32) -> u32 {
    let at = at as usize;
    bytes
        .get(at..at + 4)
        .and_then(|word| <[u8; 4]>::try_from(word).ok())
        .map_or(0, u32::from_le_bytes)
}

#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
fn write_u32(out: &mut [u8], at: u32, value: u32) {
    let at = at as usize;
    if let Some(word) = out.get_mut(at..at + 4) {
        word.copy_from_slice(&value.to_le_bytes());
    }
}

#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
fn millis(ms: u32) -> Duration {
    Duration::from_millis(u64::from(ms))
}

/// Zeroes the header's bytes and stores the identity fields.
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
fn write_identity(
    out: &mut [u8],
    size: u32,
    fields: &[(u32, u32, HeaderFault)],
) -> Result<(), HeaderFault> {
    let header = out.get_mut(..size as usize).ok_or(HeaderFault::TooShort)?;
    header.fill(0);
    for &(at, value, _) in fields {
        write_u32(header, at, value);
    }
    Ok(())
}

/// `TooShort`, then the first identity field that differs, then
/// `SectionSize`.
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
fn check_identity(
    header: &[u8],
    size: u32,
    fields: &[(u32, u32, HeaderFault)],
    section_len: u64,
    section_size: u64,
) -> Result<(), HeaderFault> {
    if header.len() < size as usize {
        return Err(HeaderFault::TooShort);
    }
    if let Some(&(_, _, fault)) = fields
        .iter()
        .find(|&&(at, value, _)| read_u32(header, at) != value)
    {
        return Err(fault);
    }
    if section_len < section_size {
        return Err(HeaderFault::SectionSize);
    }
    Ok(())
}

/// Writes a frames header into the first `FRAMES_HEADER_SIZE` bytes of
/// `out`: the identity fields, host state `HOST_STARTING`, published value
/// 0 and every other byte of the header zero. Bytes past the header are
/// left alone. Public only for the fuzz targets.
///
/// # Errors
///
/// `TooShort`, writing nothing, when `out` is shorter than the header.
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub fn write_frames_header(out: &mut [u8]) -> Result<(), HeaderFault> {
    write_identity(out, FRAMES_HEADER_SIZE, &FRAMES_IDENTITY)?;
    write_u32(out, FRAMES_OFFSET_HOST_STATE, HOST_STARTING);
    Ok(())
}

/// Writes a readers header into the first `READERS_HEADER_SIZE` bytes of
/// `out`, its beat and reserved bytes zero. Bytes past the header (the records) are
/// left alone.
///
/// # Errors
///
/// `TooShort`, writing nothing, when `out` is shorter than the header.
#[cfg_attr(
    not(any(test, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub(crate) fn write_readers_header(out: &mut [u8]) -> Result<(), HeaderFault> {
    write_identity(out, READERS_HEADER_SIZE, &READERS_IDENTITY)
}

/// The filter's check of a frames section, stated once: the C++ check of
/// the filter is the same rule. `header` is a copy of the section's first
/// bytes and `section_len` the size of the mapped section. Every identity
/// field (magic to pixel format) must equal this build's constant and the
/// section must hold `FRAMES_SECTION_SIZE` bytes; host state, published
/// value and reserved bytes are not looked at. Public only for the fuzz
/// targets.
///
/// # Errors
///
/// `TooShort` when `header` is shorter than `FRAMES_HEADER_SIZE`; else the
/// first identity field in table order that differs; else `SectionSize`.
#[cfg_attr(
    not(any(test, fuzzing)),
    expect(
        dead_code,
        reason = "the reference for the filter's C++ check, run only by tests and the fuzz target"
    )
)]
pub fn check_frames_header(header: &[u8], section_len: u64) -> Result<(), HeaderFault> {
    check_identity(
        header,
        FRAMES_HEADER_SIZE,
        &FRAMES_IDENTITY,
        section_len,
        FRAMES_SECTION_SIZE,
    )
}

/// The slot both sides take for a published value: (value / 2) mod 3.
/// At the 32-bit wrap slot 0 comes round after two writes instead of three,
/// once in 2^31 frames; a reader slow at that moment fails its sequence
/// check and delivers nothing for that tick.
#[cfg_attr(
    not(any(test, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub(crate) const fn slot_of(published: u32) -> u32 {
    (published / 2) % SLOT_COUNT
}

/// The host's next write after `published`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(
    not(any(test, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub(crate) struct SlotWrite {
    /// The slot written: never the one `published` names.
    pub slot: u32,
    /// The slot's sequence value while it is written, odd.
    pub writing: u32,
    /// The sequence value stored when the slot is written, then published.
    pub written: u32,
}

/// The next write after `published`: the published value grows by two
/// (wrapping); 0 has no meaning of its own, since a zero-filled section's
/// stamp 0 already fails the freshness check.
#[cfg_attr(
    not(any(test, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub(crate) const fn next_write(published: u32) -> SlotWrite {
    let written = published.wrapping_add(2);
    SlotWrite {
        slot: slot_of(written),
        writing: written.wrapping_sub(1),
        written,
    }
}

/// What the host remembers of one record between scans.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
struct Seen {
    token: u32,
    heartbeat: u32,
    changed_at: Duration,
}

/// What the host remembers of the readers table between scans: per record
/// the token and heartbeat last seen and when they last changed, on the
/// host's own monotonic clock; when the last scan ran, and whether it came
/// after a gap. `Default` is a table of free records. Holds reader tokens:
/// not to be logged, `Debug` notwithstanding. Public only for the fuzz
/// targets.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub struct ReaderMemory {
    records: [Seen; RECORD_COUNT as usize],
    last_scan: Duration,
    last_scan_after_gap: bool,
}

impl ReaderMemory {
    /// A memory of `records` (token, heartbeat, time of the last change)
    /// and a last scan at `last_scan`, itself after a gap when
    /// `last_scan_after_gap`, so a fuzz target can start a scan from any
    /// state. Public only for the fuzz targets.
    #[cfg_attr(
        not(any(test, fuzzing)),
        expect(
            dead_code,
            reason = "only the fuzz target builds a memory from raw values"
        )
    )]
    pub fn from_raw(
        last_scan: Duration,
        last_scan_after_gap: bool,
        records: [(u32, u32, Duration); 32],
    ) -> Self {
        Self {
            records: records.map(|(token, heartbeat, changed_at)| Seen {
                token,
                heartbeat,
                changed_at,
            }),
            last_scan,
            last_scan_after_gap,
        }
    }
}

/// One scan's result. Holds reader tokens: not to be logged, `Debug`
/// notwithstanding. Public only for the fuzz targets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub struct Scan {
    /// The readers counted: `counted.count_ones()`, at most 32.
    pub count: u32,
    /// Bit i set when record i is counted.
    pub counted: u32,
    /// Bit i set when record i holds `tokens[i]` and its heartbeat has not
    /// moved for the timeout: the host frees it with a compare-and-swap of
    /// exactly that token (ADR-0021). The swap fails if the record was
    /// cleared or claimed anew in between; a reader whose heartbeat only
    /// moved in between keeps its token, so it loses the record and claims
    /// again, as ADR-0021 has a filter do. Never set together with the same
    /// bit of `counted`.
    pub free: u32,
    /// The token read from each record.
    pub tokens: [u32; 32],
}

/// Counts the readers in a copy of the `Readers` section, updating
/// `memory`. `now` is the host's own monotonic clock; a clock that went
/// back counts as no time passed. A record is counted when its token is
/// nonzero and it is new, its heartbeat moved, or it moved less than
/// `READER_TIMEOUT_MS` ago; a nonzero record that has not moved for the
/// timeout is marked to free instead. Allocates nothing and never panics.
/// Public only for the fuzz targets.
///
/// A scan more than `SCAN_GAP_MS` after the previous one follows a stall of
/// the host itself, in which the readers most likely stood still too: it
/// gives every record a fresh timeout from `now`, unless the previous scan
/// already did, so that a host that only ever scans after gaps still frees
/// a dead reader on its second scan. The caller owes a scan at least about
/// once a second (the host's one-second wait on `Wake`); then no scan is a
/// gap and a dead reader is freed by the first scan at least the timeout
/// after its last heartbeat, that is within the timeout plus one scan
/// interval. A host whose long gaps alternate with short intervals gets a
/// fresh timeout at every gap and may count a dead reader for as long as
/// it keeps that pattern.
///
/// # Errors
///
/// The header's fault (`TooShort`, an identity field, or `SectionSize` when
/// `table` is shorter than `READERS_SECTION_SIZE`), leaving `memory`
/// untouched; the caller then reports the count as unknown.
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
pub fn scan_readers(
    table: &[u8],
    now: Duration,
    memory: &mut ReaderMemory,
) -> Result<Scan, HeaderFault> {
    check_identity(
        table,
        READERS_HEADER_SIZE,
        &READERS_IDENTITY,
        table.len() as u64,
        READERS_SECTION_SIZE,
    )?;
    let after_gap = now.saturating_sub(memory.last_scan) > millis(SCAN_GAP_MS);
    let fresh_timeout = after_gap && !memory.last_scan_after_gap;
    memory.last_scan = now;
    memory.last_scan_after_gap = after_gap;
    let mut scan = Scan::default();
    for (i, seen) in memory.records.iter_mut().enumerate() {
        let at = READERS_HEADER_SIZE + i as u32 * RECORD_SIZE;
        let token = read_u32(table, at + RECORD_OFFSET_TOKEN);
        let heartbeat = read_u32(table, at + RECORD_OFFSET_HEARTBEAT);
        scan.tokens[i] = token;
        if fresh_timeout {
            seen.changed_at = now;
        }
        match judge(seen, token, heartbeat, now) {
            Verdict::Free => {}
            Verdict::Counted => scan.counted |= 1 << i,
            Verdict::Stale => scan.free |= 1 << i,
        }
    }
    scan.count = scan.counted.count_ones();
    Ok(scan)
}

#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
enum Verdict {
    /// Token 0: nobody holds the record.
    Free,
    Counted,
    /// Held, but still for the timeout.
    Stale,
}

/// One record's rule; updates what is remembered of it.
#[cfg_attr(
    not(any(test, fuzzing, windows)),
    expect(dead_code, reason = "used by the Windows transport")
)]
fn judge(seen: &mut Seen, token: u32, heartbeat: u32, now: Duration) -> Verdict {
    if token == 0 {
        *seen = Seen::default();
        return Verdict::Free;
    }
    if token != seen.token {
        *seen = Seen {
            token,
            heartbeat,
            changed_at: now,
        };
        return Verdict::Counted;
    }
    if heartbeat != seen.heartbeat {
        seen.heartbeat = heartbeat;
        seen.changed_at = now;
        return Verdict::Counted;
    }
    if now.saturating_sub(seen.changed_at) < millis(READER_TIMEOUT_MS) {
        Verdict::Counted
    } else {
        Verdict::Stale
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn frames_header() -> [u8; 64] {
        let mut header = [0; 64];
        write_frames_header(&mut header).unwrap();
        header
    }

    /// A valid readers table holding `records` as (index, token, heartbeat).
    fn table(records: &[(u32, u32, u32)]) -> [u8; 288] {
        let mut table = [0; 288];
        write_readers_header(&mut table).unwrap();
        for &(i, token, heartbeat) in records {
            let at = READERS_HEADER_SIZE + i * RECORD_SIZE;
            write_u32(&mut table, at + RECORD_OFFSET_TOKEN, token);
            write_u32(&mut table, at + RECORD_OFFSET_HEARTBEAT, heartbeat);
        }
        table
    }

    fn at(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    fn scan(table: &[u8], ms: u64, memory: &mut ReaderMemory) -> Scan {
        scan_readers(table, at(ms), memory).unwrap()
    }

    fn bit(i: u32) -> u32 {
        1 << i
    }

    #[test]
    fn the_structs_have_the_documented_sizes_and_offsets() {
        let fields = [
            ("FramesHeader", size_of::<FramesHeader>(), 64),
            ("magic", offset_of!(FramesHeader, magic), 0),
            (
                "layout_version",
                offset_of!(FramesHeader, layout_version),
                4,
            ),
            ("header_size", offset_of!(FramesHeader, header_size), 8),
            ("slot_count", offset_of!(FramesHeader, slot_count), 12),
            ("slot_size", offset_of!(FramesHeader, slot_size), 16),
            (
                "slot_header_size",
                offset_of!(FramesHeader, slot_header_size),
                20,
            ),
            ("width", offset_of!(FramesHeader, width), 24),
            ("height", offset_of!(FramesHeader, height), 28),
            ("row_stride", offset_of!(FramesHeader, row_stride), 32),
            ("pixel_format", offset_of!(FramesHeader, pixel_format), 36),
            ("host_state", offset_of!(FramesHeader, host_state), 40),
            ("published", offset_of!(FramesHeader, published), 44),
            ("reserved", offset_of!(FramesHeader, reserved), 48),
            ("SlotHeader", size_of::<SlotHeader>(), 64),
            ("sequence", offset_of!(SlotHeader, sequence), 0),
            ("reserved0", offset_of!(SlotHeader, reserved0), 4),
            ("stamp", offset_of!(SlotHeader, stamp), 8),
            ("slot reserved", offset_of!(SlotHeader, reserved), 16),
            ("ReadersHeader", size_of::<ReadersHeader>(), 32),
            ("readers magic", offset_of!(ReadersHeader, magic), 0),
            (
                "readers version",
                offset_of!(ReadersHeader, layout_version),
                4,
            ),
            (
                "readers header_size",
                offset_of!(ReadersHeader, header_size),
                8,
            ),
            ("record_count", offset_of!(ReadersHeader, record_count), 12),
            ("record_size", offset_of!(ReadersHeader, record_size), 16),
            ("host_beat", offset_of!(ReadersHeader, host_beat), 20),
            ("readers reserved", offset_of!(ReadersHeader, reserved), 24),
            ("ReaderRecord", size_of::<ReaderRecord>(), 8),
            ("token", offset_of!(ReaderRecord, token), 0),
            ("heartbeat", offset_of!(ReaderRecord, heartbeat), 4),
        ];
        for (name, actual, documented) in fields {
            assert_eq!(actual, documented, "{name}");
        }
        assert_eq!(FRAMES_SECTION_SIZE, 11_059_456);
        assert_eq!(READERS_SECTION_SIZE, 288);
    }

    #[test]
    fn a_written_header_is_accepted() {
        assert_eq!(
            check_frames_header(&frames_header(), FRAMES_SECTION_SIZE),
            Ok(())
        );
        assert!(scan_readers(&table(&[]), at(0), &mut ReaderMemory::default()).is_ok());
    }

    #[test]
    fn a_written_frames_header_has_these_bytes() {
        let mut expected = Vec::new();
        expected.extend_from_slice(b"GRMF");
        for word in [2_u32, 64, 3, 3_686_464, 64, 1280, 720, 5120, 1, 1, 0] {
            expected.extend_from_slice(&word.to_le_bytes());
        }
        expected.extend_from_slice(&[0; 16]);
        assert_eq!(frames_header().as_slice(), expected.as_slice());
    }

    #[test]
    fn a_written_readers_header_has_these_bytes() {
        let mut expected = Vec::new();
        expected.extend_from_slice(b"GRMR");
        for word in [2_u32, 32, 32, 8] {
            expected.extend_from_slice(&word.to_le_bytes());
        }
        expected.extend_from_slice(&[0; 12]);
        let mut header = [0xAA; 32];
        write_readers_header(&mut header).unwrap();
        assert_eq!(header.as_slice(), expected.as_slice());
    }

    #[test]
    fn the_beat_sits_in_the_first_reserved_word() {
        assert_eq!(READERS_OFFSET_HOST_BEAT, 20);
        assert_eq!(READERS_OFFSET_RESERVED, READERS_OFFSET_HOST_BEAT + 4);
        assert_eq!(
            READERS_OFFSET_RESERVED as usize + size_of::<[u32; 2]>(),
            READERS_HEADER_SIZE as usize
        );
    }

    #[test]
    fn write_readers_header_leaves_the_beat_zero() {
        let mut header = [0xAA; 32];
        write_readers_header(&mut header).unwrap();
        assert_eq!(read_u32(&header, READERS_OFFSET_HOST_BEAT), 0);
    }

    #[test]
    fn a_table_with_a_nonzero_beat_still_counts() {
        let records = [(0, 5, 1), (31, 6, 1)];
        let mut memory = ReaderMemory::default();
        let plain = scan(&table(&records), 0, &mut memory);
        let mut beating = table(&records);
        let mut beaten = ReaderMemory::default();
        for beat in [1, 0x8000_0000, u32::MAX] {
            write_u32(&mut beating, READERS_OFFSET_HOST_BEAT, beat);
            assert_eq!(scan(&beating, 0, &mut beaten), plain, "{beat:#x}");
        }
    }

    /// A reader whose handles were let go on a still beat keeps its record
    /// and its token (ADR-0021's amendment of 2026-12-02); when it reopens
    /// and counts on before the next scan, that scan sees the heartbeat
    /// moved and counts it. Recorded as the host sees it: scans a second
    /// apart, the reader gone from 1050 to 1700 ms, counting again after.
    #[test]
    fn a_reader_that_let_go_and_reopened_within_a_scan_is_not_freed() {
        let mut memory = ReaderMemory::default();
        for (ms, heartbeat) in [(0, 1), (1000, 30), (2000, 40), (3000, 70)] {
            let result = scan(&table(&[(4, 0xBEEF, heartbeat)]), ms, &mut memory);
            assert_eq!((result.counted, result.free), (bit(4), 0), "{ms}");
        }
    }

    #[test]
    fn writing_a_header_leaves_bytes_past_it_alone() {
        let mut out = [0xAA; 100];
        write_frames_header(&mut out).unwrap();
        assert!(out[64..].iter().all(|&b| b == 0xAA));
        let mut out = [0xAA; 300];
        write_readers_header(&mut out).unwrap();
        assert!(out[32..].iter().all(|&b| b == 0xAA));
        let mut short = [0xAA; 63];
        assert_eq!(write_frames_header(&mut short), Err(HeaderFault::TooShort));
        assert!(short.iter().all(|&b| b == 0xAA));
        let mut short = [0xAA; 31];
        assert_eq!(write_readers_header(&mut short), Err(HeaderFault::TooShort));
        assert!(short.iter().all(|&b| b == 0xAA));
    }

    #[test]
    fn each_identity_field_changed_is_refused_and_named() {
        let fields = [
            (0, HeaderFault::Magic),
            (4, HeaderFault::LayoutVersion),
            (8, HeaderFault::HeaderSize),
            (12, HeaderFault::SlotCount),
            (16, HeaderFault::SlotSize),
            (20, HeaderFault::SlotHeaderSize),
            (24, HeaderFault::Width),
            (28, HeaderFault::Height),
            (32, HeaderFault::RowStride),
            (36, HeaderFault::PixelFormat),
        ];
        for (offset, fault) in fields {
            for change in [1_u32, 0x100, 0x1_0000, 0x100_0000] {
                let mut header = frames_header();
                let value = read_u32(&header, offset) ^ change;
                write_u32(&mut header, offset, value);
                assert_eq!(
                    check_frames_header(&header, FRAMES_SECTION_SIZE),
                    Err(fault),
                    "offset {offset} xor {change:#x}"
                );
            }
        }
    }

    #[test]
    fn each_identity_field_of_the_readers_header_changed_is_refused() {
        let fields = [
            (0, HeaderFault::Magic),
            (4, HeaderFault::LayoutVersion),
            (8, HeaderFault::HeaderSize),
            (12, HeaderFault::RecordCount),
            (16, HeaderFault::RecordSize),
        ];
        for (offset, fault) in fields {
            for change in [1_u32, 0x100, 0x1_0000, 0x100_0000] {
                let mut table = table(&[]);
                let value = read_u32(&table, offset) ^ change;
                write_u32(&mut table, offset, value);
                let result = scan_readers(&table, at(0), &mut ReaderMemory::default());
                assert_eq!(result, Err(fault), "offset {offset} xor {change:#x}");
            }
        }
    }

    #[test]
    fn state_published_and_reserved_bytes_do_not_matter() {
        let mut header = frames_header();
        header[40..].fill(0xFF);
        assert_eq!(check_frames_header(&header, FRAMES_SECTION_SIZE), Ok(()));
        let mut table = table(&[]);
        table[READERS_OFFSET_HOST_BEAT as usize..32].fill(0xFF);
        assert!(scan_readers(&table, at(0), &mut ReaderMemory::default()).is_ok());
    }

    #[test]
    fn a_short_header_or_a_short_section_is_refused() {
        let header = frames_header();
        for len in [0, 1, 63] {
            assert_eq!(
                check_frames_header(&header[..len], FRAMES_SECTION_SIZE),
                Err(HeaderFault::TooShort),
                "{len} bytes"
            );
        }
        assert_eq!(
            check_frames_header(&header, FRAMES_SECTION_SIZE - 1),
            Err(HeaderFault::SectionSize)
        );
        assert_eq!(check_frames_header(&header, u64::MAX), Ok(()));
        let table = table(&[]);
        let mut memory = ReaderMemory::default();
        for (len, fault) in [
            (0, HeaderFault::TooShort),
            (31, HeaderFault::TooShort),
            (32, HeaderFault::SectionSize),
            (287, HeaderFault::SectionSize),
        ] {
            assert_eq!(scan_readers(&table[..len], at(0), &mut memory), Err(fault));
        }
    }

    #[test]
    fn the_first_write_goes_to_slot_one_with_sequence_one_then_two() {
        let expected = SlotWrite {
            slot: 1,
            writing: 1,
            written: 2,
        };
        assert_eq!(next_write(0), expected);
    }

    #[test]
    fn the_slot_written_is_never_the_newest() {
        for published in [0, 2, 4, 6, u32::MAX - 5, u32::MAX - 3, u32::MAX - 1] {
            assert_ne!(
                next_write(published).slot,
                slot_of(published),
                "{published}"
            );
        }
    }

    #[test]
    fn the_three_slots_recur_in_order_away_from_the_wrap() {
        let slots: Vec<u32> = [0, 2, 4, 6, 8, 10, 600, 602, 604].map(slot_of).to_vec();
        assert_eq!(slots, [0, 1, 2, 0, 1, 2, 0, 1, 2]);
    }

    #[test]
    fn the_writes_across_the_wrap_never_take_the_newest_slot() {
        let mut published = u32::MAX - 3;
        let mut slots = Vec::new();
        for _ in 0..3 {
            let write = next_write(published);
            assert_ne!(write.slot, slot_of(published));
            slots.push(write.slot);
            published = write.written;
        }
        assert_eq!(slots, [1, 0, 1]);
        assert_eq!(published, 2);
    }

    #[test]
    fn a_free_record_is_not_counted_whatever_its_heartbeat() {
        let mut memory = ReaderMemory::default();
        for (ms, heartbeat) in [(0, 0), (100, 7), (200, 8), (1500, 8)] {
            let result = scan(
                &table(&[(0, 0, heartbeat), (31, 0, heartbeat)]),
                ms,
                &mut memory,
            );
            assert_eq!(
                (result.count, result.counted, result.free),
                (0, 0, 0),
                "{ms}"
            );
        }
    }

    #[test]
    fn a_record_is_counted_at_first_sight() {
        let result = scan(
            &table(&[(0, 5, 0), (31, 6, 0)]),
            0,
            &mut ReaderMemory::default(),
        );
        assert_eq!(result.count, 2);
        assert_eq!(result.counted, bit(0) | bit(31));
        assert_eq!((result.tokens[0], result.tokens[31]), (5, 6));
    }

    #[test]
    fn a_moving_heartbeat_is_counted() {
        let mut memory = ReaderMemory::default();
        let mut result = scan(&table(&[(0, 5, 1), (31, 6, 1)]), 0, &mut memory);
        for (ms, heartbeat) in [(900, 2), (1800, 3), (2700, 4)] {
            result = scan(
                &table(&[(0, 5, heartbeat), (31, 6, heartbeat)]),
                ms,
                &mut memory,
            );
            assert_eq!(result.counted, bit(0) | bit(31), "{ms}");
        }
        assert_eq!(result.free, 0);
    }

    #[test]
    fn a_still_record_is_freed_after_the_timeout_and_not_before() {
        let mut memory = ReaderMemory::default();
        let still = table(&[(0, 5, 1), (31, 6, 1)]);
        scan(&still, 0, &mut memory);
        let before = scan(&still, 999, &mut memory);
        assert_eq!((before.counted, before.free), (bit(0) | bit(31), 0));
        let after = scan(&still, 1000, &mut memory);
        assert_eq!((after.count, after.counted), (0, 0));
        assert_eq!(after.free, bit(0) | bit(31));
        assert_eq!((after.tokens[0], after.tokens[31]), (5, 6));
    }

    #[test]
    fn a_record_counted_since_its_last_change_is_freed_a_timeout_after_it() {
        let mut memory = ReaderMemory::default();
        scan(&table(&[(0, 5, 1), (31, 6, 1)]), 0, &mut memory);
        let moved = table(&[(0, 5, 2), (31, 6, 2)]);
        assert_eq!(scan(&moved, 900, &mut memory).counted, bit(0) | bit(31));
        assert_eq!(scan(&moved, 1500, &mut memory).counted, bit(0) | bit(31));
        let freed = scan(&moved, 1900, &mut memory);
        assert_eq!((freed.counted, freed.free), (0, bit(0) | bit(31)));
    }

    #[test]
    fn a_token_that_changed_is_a_new_reader() {
        let mut memory = ReaderMemory::default();
        scan(&table(&[(0, 5, 1), (31, 6, 1)]), 0, &mut memory);
        let result = scan(&table(&[(0, 7, 1), (31, 8, 1)]), 2000, &mut memory);
        assert_eq!((result.counted, result.free), (bit(0) | bit(31), 0));
    }

    #[test]
    fn a_clock_that_went_back_frees_nothing() {
        let mut memory = ReaderMemory::default();
        let still = table(&[(0, 5, 1), (31, 6, 1)]);
        scan(&still, 5000, &mut memory);
        let result = scan(&still, 1000, &mut memory);
        assert_eq!((result.counted, result.free), (bit(0) | bit(31), 0));
    }

    #[test]
    fn a_bad_readers_header_leaves_the_memory_alone() {
        let mut memory = ReaderMemory::default();
        scan(&table(&[(0, 5, 1), (31, 6, 1)]), 100, &mut memory);
        let remembered = memory.clone();
        let mut bad = table(&[(0, 9, 9)]);
        bad[0] ^= 1;
        assert_eq!(
            scan_readers(&bad, at(5000), &mut memory),
            Err(HeaderFault::Magic)
        );
        assert_eq!(memory, remembered);
    }

    #[test]
    fn a_free_record_forgets_what_was_remembered() {
        let mut memory = ReaderMemory::default();
        let held = table(&[(0, 5, 1), (31, 6, 1)]);
        scan(&held, 0, &mut memory);
        scan(&table(&[]), 900, &mut memory);
        assert_eq!(
            memory,
            ReaderMemory::from_raw(at(900), false, [(0, 0, at(0)); 32])
        );
        // The same token and heartbeat again are a first sight, counted from
        // now and not from the first scan.
        assert_eq!(scan(&held, 1800, &mut memory).counted, bit(0) | bit(31));
        assert_eq!(scan(&held, 2700, &mut memory).counted, bit(0) | bit(31));
    }

    #[test]
    fn a_dead_reader_is_freed_when_scans_come_slightly_late() {
        let mut memory = ReaderMemory::default();
        scan(&table(&[(0, 5, 1), (31, 6, 1)]), 0, &mut memory);
        // Alive at the second scan, dead after it.
        let last = table(&[(0, 5, 2), (31, 6, 2)]);
        assert_eq!(scan(&last, 1010, &mut memory).counted, bit(0) | bit(31));
        let result = scan(&last, 2020, &mut memory);
        assert_eq!((result.counted, result.free), (0, bit(0) | bit(31)));
    }

    #[test]
    fn a_scan_after_a_gap_longer_than_twice_the_timeout_frees_nothing() {
        let mut memory = ReaderMemory::default();
        let still = table(&[(0, 5, 1), (31, 6, 1)]);
        scan(&still, 0, &mut memory);
        let after_gap = scan(&still, 2001, &mut memory);
        assert_eq!((after_gap.counted, after_gap.free), (bit(0) | bit(31), 0));
        assert_eq!(scan(&still, 3000, &mut memory).free, 0);
        assert_eq!(scan(&still, 3001, &mut memory).free, bit(0) | bit(31));
    }

    #[test]
    fn consecutive_gaps_still_free_a_dead_reader() {
        let mut memory = ReaderMemory::default();
        let still = table(&[(0, 5, 1), (31, 6, 1)]);
        scan(&still, 0, &mut memory);
        // The first scan after a gap gives the records a fresh timeout; the
        // next gap does not give another.
        assert_eq!(scan(&still, 2100, &mut memory).free, 0);
        assert_eq!(scan(&still, 4200, &mut memory).free, bit(0) | bit(31));
        assert_eq!(scan(&still, 6300, &mut memory).free, bit(0) | bit(31));
    }

    #[test]
    fn records_in_different_states_get_their_own_bits() {
        let mut memory = ReaderMemory::default();
        scan(&table(&[(3, 7, 1), (29, 9, 1)]), 0, &mut memory);
        let result = scan(&table(&[(3, 7, 2), (29, 9, 1)]), 1000, &mut memory);
        assert_eq!((result.counted, result.free), (bit(3), bit(29)));
        assert_eq!(result.tokens[29], 9);
    }

    #[test]
    fn the_first_differing_field_in_table_order_is_named() {
        let mut header = frames_header();
        write_u32(&mut header, FRAMES_OFFSET_MAGIC, 0);
        write_u32(&mut header, FRAMES_OFFSET_PIXEL_FORMAT, 0);
        let result = check_frames_header(&header, FRAMES_SECTION_SIZE);
        assert_eq!(result, Err(HeaderFault::Magic));
        let mut header = frames_header();
        write_u32(&mut header, FRAMES_OFFSET_WIDTH, 0);
        let result = check_frames_header(&header, FRAMES_SECTION_SIZE - 1);
        assert_eq!(result, Err(HeaderFault::Width));
    }

    #[test]
    fn a_stale_record_stays_stale_on_the_next_scan() {
        let mut memory = ReaderMemory::default();
        let still = table(&[(0, 5, 1), (31, 6, 1)]);
        scan(&still, 0, &mut memory);
        assert_eq!(scan(&still, 1000, &mut memory).free, bit(0) | bit(31));
        let again = scan(&still, 1500, &mut memory);
        assert_eq!((again.counted, again.free), (0, bit(0) | bit(31)));
    }

    #[test]
    fn a_scan_exactly_the_gap_after_the_last_is_not_a_gap() {
        let mut memory = ReaderMemory::default();
        let still = table(&[(0, 5, 1), (31, 6, 1)]);
        scan(&still, 0, &mut memory);
        assert_eq!(scan(&still, 2000, &mut memory).free, bit(0) | bit(31));
    }

    /// Every `pub` constant of this file, which is what the header exports.
    const EXPORTED: [(&str, u64); 51] = [
        ("LAYOUT_VERSION", LAYOUT_VERSION as u64),
        ("FRAMES_MAGIC", FRAMES_MAGIC as u64),
        ("FRAMES_HEADER_SIZE", FRAMES_HEADER_SIZE as u64),
        ("SLOT_COUNT", SLOT_COUNT as u64),
        ("SLOT_SIZE", SLOT_SIZE as u64),
        ("SLOT_HEADER_SIZE", SLOT_HEADER_SIZE as u64),
        ("WIDTH", WIDTH as u64),
        ("HEIGHT", HEIGHT as u64),
        ("ROW_STRIDE", ROW_STRIDE as u64),
        ("PIXEL_FORMAT_BGRA", PIXEL_FORMAT_BGRA as u64),
        ("HOST_STARTING", HOST_STARTING as u64),
        ("HOST_RUNNING", HOST_RUNNING as u64),
        ("HOST_STOPPING", HOST_STOPPING as u64),
        ("FRAMES_SECTION_SIZE", FRAMES_SECTION_SIZE),
        ("READERS_MAGIC", READERS_MAGIC as u64),
        ("READERS_HEADER_SIZE", READERS_HEADER_SIZE as u64),
        ("RECORD_COUNT", RECORD_COUNT as u64),
        ("RECORD_SIZE", RECORD_SIZE as u64),
        ("READERS_SECTION_SIZE", READERS_SECTION_SIZE),
        ("FRESHNESS_LIMIT_MS", FRESHNESS_LIMIT_MS as u64),
        ("READER_TIMEOUT_MS", READER_TIMEOUT_MS as u64),
        ("HOST_RETRY_MS", HOST_RETRY_MS as u64),
        ("SCAN_GAP_MS", SCAN_GAP_MS as u64),
        ("HOST_BEAT_PERIOD_MS", HOST_BEAT_PERIOD_MS as u64),
        ("HOST_BEAT_TIMEOUT_MS", HOST_BEAT_TIMEOUT_MS as u64),
        ("FRAMES_OFFSET_MAGIC", FRAMES_OFFSET_MAGIC as u64),
        (
            "FRAMES_OFFSET_LAYOUT_VERSION",
            FRAMES_OFFSET_LAYOUT_VERSION as u64,
        ),
        (
            "FRAMES_OFFSET_HEADER_SIZE",
            FRAMES_OFFSET_HEADER_SIZE as u64,
        ),
        ("FRAMES_OFFSET_SLOT_COUNT", FRAMES_OFFSET_SLOT_COUNT as u64),
        ("FRAMES_OFFSET_SLOT_SIZE", FRAMES_OFFSET_SLOT_SIZE as u64),
        (
            "FRAMES_OFFSET_SLOT_HEADER_SIZE",
            FRAMES_OFFSET_SLOT_HEADER_SIZE as u64,
        ),
        ("FRAMES_OFFSET_WIDTH", FRAMES_OFFSET_WIDTH as u64),
        ("FRAMES_OFFSET_HEIGHT", FRAMES_OFFSET_HEIGHT as u64),
        ("FRAMES_OFFSET_ROW_STRIDE", FRAMES_OFFSET_ROW_STRIDE as u64),
        (
            "FRAMES_OFFSET_PIXEL_FORMAT",
            FRAMES_OFFSET_PIXEL_FORMAT as u64,
        ),
        ("FRAMES_OFFSET_HOST_STATE", FRAMES_OFFSET_HOST_STATE as u64),
        ("FRAMES_OFFSET_PUBLISHED", FRAMES_OFFSET_PUBLISHED as u64),
        ("FRAMES_OFFSET_RESERVED", FRAMES_OFFSET_RESERVED as u64),
        ("SLOT_OFFSET_SEQUENCE", SLOT_OFFSET_SEQUENCE as u64),
        ("SLOT_OFFSET_RESERVED0", SLOT_OFFSET_RESERVED0 as u64),
        ("SLOT_OFFSET_STAMP", SLOT_OFFSET_STAMP as u64),
        ("SLOT_OFFSET_RESERVED", SLOT_OFFSET_RESERVED as u64),
        ("READERS_OFFSET_MAGIC", READERS_OFFSET_MAGIC as u64),
        (
            "READERS_OFFSET_LAYOUT_VERSION",
            READERS_OFFSET_LAYOUT_VERSION as u64,
        ),
        (
            "READERS_OFFSET_HEADER_SIZE",
            READERS_OFFSET_HEADER_SIZE as u64,
        ),
        (
            "READERS_OFFSET_RECORD_COUNT",
            READERS_OFFSET_RECORD_COUNT as u64,
        ),
        (
            "READERS_OFFSET_RECORD_SIZE",
            READERS_OFFSET_RECORD_SIZE as u64,
        ),
        ("READERS_OFFSET_HOST_BEAT", READERS_OFFSET_HOST_BEAT as u64),
        ("READERS_OFFSET_RESERVED", READERS_OFFSET_RESERVED as u64),
        ("RECORD_OFFSET_TOKEN", RECORD_OFFSET_TOKEN as u64),
        ("RECORD_OFFSET_HEARTBEAT", RECORD_OFFSET_HEARTBEAT as u64),
    ];

    /// A C integer literal as cbindgen writes it: decimal or hex, with or
    /// without an unsigned suffix.
    fn c_integer(text: &str) -> Option<u64> {
        let digits = text.trim_end_matches(['u', 'U', 'l', 'L']);
        match digits.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16).ok(),
            None => digits.parse().ok(),
        }
    }

    /// A C wide string literal with `\\` escapes, un-escaped.
    fn c_wide_string(text: &str) -> Option<String> {
        let inner = text.strip_prefix("L\"")?.strip_suffix('"')?;
        Some(inner.replace("\\\\", "\\"))
    }

    #[test]
    fn the_checked_in_header_names_the_same_objects() {
        let header = include_str!("../../../../platform/windows/src/garim_transport.h");
        let mut seen = Vec::new();
        for line in header.lines() {
            let Some(define) = line.strip_prefix("#define GARIM_") else {
                continue;
            };
            let (name, value) = define.split_once(' ').unwrap();
            let value = value.trim();
            match name {
                "FRAMES_NAME" => assert_eq!(c_wide_string(value).unwrap(), FRAMES_NAME),
                "READERS_NAME" => assert_eq!(c_wide_string(value).unwrap(), READERS_NAME),
                "WAKE_NAME" => assert_eq!(c_wide_string(value).unwrap(), WAKE_NAME),
                "CAMERA_CLSID_TEXT" => assert_eq!(c_wide_string(value).unwrap(), CAMERA_CLSID),
                // Not the transport's: the next test compares them.
                _ if START_NAMES.contains(&name) => continue,
                _ => {
                    let rust = EXPORTED.iter().find(|(rust, _)| *rust == name);
                    assert_eq!(rust.map(|(_, v)| *v), c_integer(value), "GARIM_{name}");
                }
            }
            seen.push(name);
        }
        for (name, _) in EXPORTED {
            assert!(seen.contains(&name), "the header lacks GARIM_{name}");
        }
        let strings = [
            "FRAMES_NAME",
            "READERS_NAME",
            "WAKE_NAME",
            "CAMERA_CLSID_TEXT",
        ];
        for name in strings {
            assert!(seen.contains(&name), "the header lacks GARIM_{name}");
        }
        assert_eq!(seen.len(), EXPORTED.len() + strings.len(), "{seen:?}");
        let names = [
            (FRAMES_NAME, "Frames"),
            (READERS_NAME, "Readers"),
            (WAKE_NAME, "Wake"),
        ];
        for (name, object) in names {
            assert_eq!(
                name,
                format!("Local\\GarimCamera.{LAYOUT_VERSION}.{object}")
            );
        }
    }

    /// The header's names for starting the host, which are no part of the
    /// layout (ADR-0021, "Starting the host").
    const START_NAMES: [&str; 4] = [
        "STARTED_BY_CAMERA_ARGUMENT",
        "HOST_FILE_NAME",
        "INSTALL_DIRECTORY_NAME",
        "FILTERS_DIRECTORY_NAME",
    ];

    #[test]
    fn the_filters_argument_and_path_names_match_the_header() {
        let header = include_str!("../../../../platform/windows/src/garim_transport.h");
        let expected = [
            crate::STARTED_BY_CAMERA_ARGUMENT,
            HOST_FILE_NAME,
            INSTALL_DIRECTORY_NAME,
            FILTERS_DIRECTORY_NAME,
        ];
        for (name, rust) in START_NAMES.iter().zip(expected) {
            let prefix = format!("#define GARIM_{name} ");
            let defines: Vec<&str> = header
                .lines()
                .filter_map(|line| line.strip_prefix(prefix.as_str()))
                .collect();
            assert_eq!(defines.len(), 1, "the header defines GARIM_{name} once");
            assert_eq!(
                c_wide_string(defines[0].trim()).as_deref(),
                Some(rust),
                "GARIM_{name}"
            );
        }
    }

    fn seeds_dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds")
    }

    #[test]
    fn the_seed_verdicts_hold() {
        let dir = seeds_dir();
        let verdicts = std::fs::read_to_string(dir.join("windows_frames_header.verdicts")).unwrap();
        let mut listed = Vec::new();
        for line in verdicts.lines() {
            let (name, verdict) = line.split_once(' ').unwrap();
            let seed = std::fs::read(dir.join("windows_frames_header").join(name)).unwrap();
            let (len, header) = seed.split_first_chunk::<8>().unwrap();
            let result = check_frames_header(header, u64::from_le_bytes(*len));
            let got = result.map_or_else(|fault| format!("{fault:?}"), |()| "ok".to_owned());
            assert_eq!(got, verdict, "{name}");
            listed.push(name.to_owned());
        }
        let mut files: Vec<String> = std::fs::read_dir(dir.join("windows_frames_header"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort();
        listed.sort();
        assert_eq!(files, listed);
    }

    /// One readers seed: `now`, the last scan and whether it came after a
    /// gap (one byte, 0 or 1), the 32 remembered records (token, heartbeat,
    /// time of change; times in milliseconds) and the table, all
    /// little-endian, the input format of `windows_readers_table`.
    fn readers_seed(
        now: u64,
        (last_scan, after_gap): (u64, bool),
        memory: [(u32, u32, u64); 32],
        table: &[u8],
    ) -> Vec<u8> {
        let mut seed = Vec::new();
        seed.extend_from_slice(&now.to_le_bytes());
        seed.extend_from_slice(&last_scan.to_le_bytes());
        seed.push(u8::from(after_gap));
        for (token, heartbeat, changed_at) in memory {
            seed.extend_from_slice(&token.to_le_bytes());
            seed.extend_from_slice(&heartbeat.to_le_bytes());
            seed.extend_from_slice(&changed_at.to_le_bytes());
        }
        seed.extend_from_slice(table);
        seed
    }

    /// Writes the made-up seed corpus of both fuzz targets and the header
    /// target's verdicts. Run once by hand when the layout changes:
    /// `cargo test -p garim-vcam -- --ignored write_the_fuzz_seeds`.
    #[test]
    #[ignore = "writes fuzz/seeds; run by hand when the layout changes"]
    fn write_the_fuzz_seeds() {
        let dir = seeds_dir();
        let frames = dir.join("windows_frames_header");
        std::fs::create_dir_all(&frames).unwrap();
        let header_seed = |len: u64, header: &[u8]| [&len.to_le_bytes()[..], header].concat();
        let valid = frames_header();
        let mut seeds = vec![
            (
                "valid",
                header_seed(FRAMES_SECTION_SIZE, &valid),
                "ok".to_owned(),
            ),
            (
                "short_section",
                header_seed(FRAMES_SECTION_SIZE - 1, &valid),
                "SectionSize".to_owned(),
            ),
        ];
        let mut running = valid;
        write_u32(&mut running, FRAMES_OFFSET_HOST_STATE, HOST_RUNNING);
        write_u32(&mut running, FRAMES_OFFSET_PUBLISHED, 2);
        seeds.push((
            "running",
            header_seed(FRAMES_SECTION_SIZE, &running),
            "ok".to_owned(),
        ));
        let mut two_fields = valid;
        write_u32(&mut two_fields, FRAMES_OFFSET_MAGIC, 0);
        write_u32(&mut two_fields, FRAMES_OFFSET_PIXEL_FORMAT, 0);
        seeds.push((
            "magic_and_pixel_format",
            header_seed(FRAMES_SECTION_SIZE, &two_fields),
            "Magic".to_owned(),
        ));
        let mut width = valid;
        write_u32(&mut width, FRAMES_OFFSET_WIDTH, 0);
        seeds.push((
            "width_with_short_section",
            header_seed(FRAMES_SECTION_SIZE - 1, &width),
            "Width".to_owned(),
        ));
        for (name, len) in [("truncated_0", 0), ("truncated_1", 1), ("truncated_63", 63)] {
            seeds.push((
                name,
                header_seed(FRAMES_SECTION_SIZE, &valid[..len]),
                "TooShort".to_owned(),
            ));
        }
        let names = [
            "magic",
            "layout_version",
            "header_size",
            "slot_count",
            "slot_size",
            "slot_header_size",
            "width",
            "height",
            "row_stride",
            "pixel_format",
        ];
        for (name, &(offset, value, fault)) in names.into_iter().zip(&FRAMES_IDENTITY) {
            let mut header = valid;
            write_u32(&mut header, offset, value ^ 1);
            seeds.push((
                name,
                header_seed(FRAMES_SECTION_SIZE, &header),
                format!("{fault:?}"),
            ));
        }
        seeds.sort_by_key(|&(name, _, _)| name);
        let mut verdicts = String::new();
        for (name, seed, verdict) in &seeds {
            std::fs::write(frames.join(name), seed).unwrap();
            verdicts.push_str(&format!("{name} {verdict}\n"));
        }
        std::fs::write(dir.join("windows_frames_header.verdicts"), verdicts).unwrap();

        let readers = dir.join("windows_readers_table");
        std::fs::create_dir_all(&readers).unwrap();
        let free = [(0, 0, 0); 32];
        let full: Vec<(u32, u32, u32)> = (0..32).map(|i| (i, 0x100 + i, 1)).collect();
        let remembered = std::array::from_fn(|i| (0x100 + i as u32, 1, 0));
        let mut beating = table(&full);
        write_u32(&mut beating, READERS_OFFSET_HOST_BEAT, 0x8000_0001);
        let mut bad_magic = table(&[]);
        bad_magic[0] ^= 1;
        let seeds = [
            ("empty", readers_seed(0, (0, false), free, &table(&[]))),
            (
                "full_first_sight",
                readers_seed(0, (0, false), free, &table(&full)),
            ),
            (
                "zero_tokens_with_heartbeats",
                readers_seed(
                    500,
                    (0, false),
                    remembered,
                    &table(&[(0, 0, 7), (31, 0, 9)]),
                ),
            ),
            (
                "moving_heartbeats",
                readers_seed(
                    900,
                    (0, false),
                    remembered,
                    &table(&[(0, 0x100, 2), (31, 0x11F, 2)]),
                ),
            ),
            (
                "still_past_the_timeout",
                readers_seed(1500, (1000, false), remembered, &table(&full)),
            ),
            (
                "after_a_gap",
                readers_seed(5000, (0, false), remembered, &table(&full)),
            ),
            (
                "second_gap_in_a_row",
                readers_seed(7100, (5000, true), remembered, &table(&full)),
            ),
            (
                "clock_went_back",
                readers_seed(100, (5000, false), remembered, &table(&full)),
            ),
            ("bad_magic", readers_seed(0, (0, false), free, &bad_magic)),
            (
                "nonzero_beat",
                readers_seed(1500, (1000, false), remembered, &beating),
            ),
            (
                "short_table",
                readers_seed(0, (0, false), free, &table(&[])[..287]),
            ),
        ];
        for (name, seed) in seeds {
            std::fs::write(readers.join(name), seed).unwrap();
        }
    }

    /// The bounds of a scan's result over `table`: a count that matches the
    /// counted bits, no record both counted and freed, the tokens as read,
    /// and no bit for a zero token.
    fn scan_keeps_its_bounds(table: &[u8], result: &Scan) -> Result<(), TestCaseError> {
        prop_assert!(result.count <= 32);
        prop_assert_eq!(result.count, result.counted.count_ones());
        prop_assert_eq!(result.counted & result.free, 0);
        for i in 0..RECORD_COUNT {
            let token = read_u32(table, READERS_HEADER_SIZE + i * RECORD_SIZE);
            prop_assert_eq!(result.tokens[i as usize], token, "record {}", i);
            if token == 0 {
                prop_assert_eq!((result.counted | result.free) & bit(i), 0, "record {}", i);
            }
        }
        Ok(())
    }

    proptest! {
        #[test]
        fn a_scan_of_records_that_meet_the_memory_keeps_its_bounds(
            remembered in proptest::array::uniform32((0_u32..4, 0_u32..3, 0_u64..6000)),
            records in proptest::collection::vec((0_u32..4, 0_u32..3), 32),
            last_scan in 0_u64..6000,
            last_scan_after_gap in any::<bool>(),
            now in 0_u64..6000,
        ) {
            let remembered = remembered.map(|(token, heartbeat, ms)| (token, heartbeat, at(ms)));
            let mut memory = ReaderMemory::from_raw(at(last_scan), last_scan_after_gap, remembered);
            let records: Vec<(u32, u32, u32)> =
                (0..32).zip(records).map(|(i, (token, heartbeat))| (i, token, heartbeat)).collect();
            let table = table(&records);
            let result = scan_readers(&table, at(now), &mut memory);
            prop_assert!(result.is_ok());
            if let Ok(result) = result {
                scan_keeps_its_bounds(&table, &result)?;
            }
        }

        #[test]
        fn any_table_scans_without_panic_and_within_bounds(
            records in proptest::collection::vec(any::<u8>(), 256),
            junk in proptest::collection::vec(any::<u8>(), 0..300),
            remembered in proptest::array::uniform32((any::<u32>(), any::<u32>(), any::<u64>())),
            last_scan in any::<u64>(),
            last_scan_after_gap in any::<bool>(),
            now in any::<u64>(),
        ) {
            let remembered = remembered.map(|(token, heartbeat, ms)| (token, heartbeat, at(ms)));
            let mut table = table(&[]);
            table[32..].copy_from_slice(&records);
            for bytes in [&table[..], &junk[..]] {
                let mut memory =
                    ReaderMemory::from_raw(at(last_scan), last_scan_after_gap, remembered);
                if let Ok(result) = scan_readers(bytes, at(now), &mut memory) {
                    scan_keeps_its_bounds(bytes, &result)?;
                }
            }
        }

        #[test]
        fn consecutive_published_values_never_share_a_slot(published in any::<u32>()) {
            prop_assert_ne!(slot_of(published), slot_of(published.wrapping_add(2)));
        }

        #[test]
        fn next_write_is_odd_then_even_and_two_apart(half in any::<u32>()) {
            let published = half.wrapping_mul(2);
            let write = next_write(published);
            prop_assert_eq!(write.writing % 2, 1);
            prop_assert_eq!(write.written % 2, 0);
            prop_assert_eq!(write.written, published.wrapping_add(2));
            prop_assert_eq!(write.writing, write.written.wrapping_sub(1));
            prop_assert_eq!(write.slot, slot_of(write.written));
        }
    }
}
