// SPDX-License-Identifier: GPL-3.0-or-later

#pragma once

// Generated from crates/garim-vcam/src/windows/layout.rs by cbindgen 0.29.4,
// then formatted by clang-format 19.1.5: run
// platform/windows/scripts/generate_header.sh, do not edit. The transport's
// layout and the camera's identity of ADR-0021: a change of the layout takes a
// new layout version and an ADR; the identity never changes.

#include <stddef.h>
#include <stdint.h>

#define GARIM_FRAMES_NAME L"Local\\GarimCamera.2.Frames"
#define GARIM_READERS_NAME L"Local\\GarimCamera.2.Readers"
#define GARIM_WAKE_NAME L"Local\\GarimCamera.2.Wake"
#define GARIM_CAMERA_CLSID_TEXT L"{D75DA6C3-A8AB-4E26-A7D9-52FCAD776E24}"

// Starting the host (ADR-0012 item 2, ADR-0021 "Starting the host" and
// "Where the host is"), no part of the layout: the one argument
// (STARTED_BY_CAMERA_ARGUMENT in garim-vcam), and the installed layout the
// filter requires: its own module in <Program Files>\<directory>\<filters>,
// the host at <Program Files>\<directory>\<file name> (the garim-app
// binary), Program Files being Windows' own value.
#define GARIM_STARTED_BY_CAMERA_ARGUMENT L"--started-by-camera"
#define GARIM_HOST_FILE_NAME L"garim-app.exe"
#define GARIM_INSTALL_DIRECTORY_NAME L"Garim"
#define GARIM_FILTERS_DIRECTORY_NAME L"filters"

/**
 * The layout version, the digit in the objects' names. A new layout takes
 * a new version and new names.
 */
#define GARIM_LAYOUT_VERSION 2u

/**
 * `FramesHeader::magic`: the bytes "GRMF".
 */
#define GARIM_FRAMES_MAGIC 1179472455u

/**
 * Size of `FramesHeader` in bytes, and offset of slot 0.
 */
#define GARIM_FRAMES_HEADER_SIZE 64u

/**
 * Number of frame slots.
 */
#define GARIM_SLOT_COUNT 3u

/**
 * Size of one slot in bytes: its header and the pixels.
 */
#define GARIM_SLOT_SIZE 3686464u

/**
 * Size of `SlotHeader` in bytes, and offset of the pixels in a slot; 64
 * keeps the pixels 64-byte aligned in the mapping.
 */
#define GARIM_SLOT_HEADER_SIZE 64u

/**
 * Picture width in pixels (ADR-0017).
 */
#define GARIM_WIDTH 1280u

/**
 * Picture height in pixels, top row first.
 */
#define GARIM_HEIGHT 720u

/**
 * Bytes per pixel row: four per pixel, no row padding.
 */
#define GARIM_ROW_STRIDE 5120u

/**
 * `FramesHeader::pixel_format`: BGRA, 8 bits per channel, alpha 0xFF.
 */
#define GARIM_PIXEL_FORMAT_BGRA 1u

/**
 * `FramesHeader::host_state`: the host is starting.
 */
#define GARIM_HOST_STARTING 1u

/**
 * `FramesHeader::host_state`: the host publishes frames.
 */
#define GARIM_HOST_RUNNING 2u

/**
 * `FramesHeader::host_state`: the host is leaving in order.
 */
#define GARIM_HOST_STOPPING 3u

/**
 * Size of the `Frames` section in bytes: the header and three slots.
 */
#define GARIM_FRAMES_SECTION_SIZE 11059456ull

/**
 * `ReadersHeader::magic`: the bytes "GRMR".
 */
#define GARIM_READERS_MAGIC 1380799047u

/**
 * Size of `ReadersHeader` in bytes, and offset of record 0.
 */
#define GARIM_READERS_HEADER_SIZE 32u

/**
 * Number of reader records.
 */
#define GARIM_RECORD_COUNT 32u

/**
 * Size of one `ReaderRecord` in bytes.
 */
#define GARIM_RECORD_SIZE 8u

/**
 * Size of the `Readers` section in bytes: the header and the records.
 */
#define GARIM_READERS_SECTION_SIZE 288ull

/**
 * A frame is shown only while its stamp is younger than this (ADR-0011's
 * limit, in milliseconds).
 */
#define GARIM_FRESHNESS_LIMIT_MS 333u

/**
 * A reader whose heartbeat has not changed for this long, on the host's
 * clock, is not counted and its record is freed (milliseconds).
 */
#define GARIM_READER_TIMEOUT_MS 1000u

/**
 * How long a host retries when one of the names exists already, before it
 * tells the user (milliseconds).
 */
#define GARIM_HOST_RETRY_MS 2000u

/**
 * A readers scan more than this after the previous one (milliseconds)
 * follows a gap in which the host itself stood still: it frees nothing.
 * Twice the timeout, so a host whose one-second wait comes back a little
 * late is not taken for a stalled one.
 */
#define GARIM_SCAN_GAP_MS 2000u

/**
 * While any record is claimed the host's reader watch beats at least this
 * often (milliseconds); at every wake-up of its worker in any case. Nothing
 * depends on the rate: a reader compares the beat for change only
 * (ADR-0021, amendment of 2026-12-02).
 */
#define GARIM_HOST_BEAT_PERIOD_MS 250u

/**
 * A reader that saw no change of the host's beat for more than this, on its
 * own clock, lets go of `Readers` and `Wake` (milliseconds).
 */
#define GARIM_HOST_BEAT_TIMEOUT_MS 1000u

/**
 * Offset of `FramesHeader::magic`.
 */
#define GARIM_FRAMES_OFFSET_MAGIC 0u

/**
 * Offset of `FramesHeader::layout_version`.
 */
#define GARIM_FRAMES_OFFSET_LAYOUT_VERSION 4u

/**
 * Offset of `FramesHeader::header_size`.
 */
#define GARIM_FRAMES_OFFSET_HEADER_SIZE 8u

/**
 * Offset of `FramesHeader::slot_count`.
 */
#define GARIM_FRAMES_OFFSET_SLOT_COUNT 12u

/**
 * Offset of `FramesHeader::slot_size`.
 */
#define GARIM_FRAMES_OFFSET_SLOT_SIZE 16u

/**
 * Offset of `FramesHeader::slot_header_size`.
 */
#define GARIM_FRAMES_OFFSET_SLOT_HEADER_SIZE 20u

/**
 * Offset of `FramesHeader::width`.
 */
#define GARIM_FRAMES_OFFSET_WIDTH 24u

/**
 * Offset of `FramesHeader::height`.
 */
#define GARIM_FRAMES_OFFSET_HEIGHT 28u

/**
 * Offset of `FramesHeader::row_stride`.
 */
#define GARIM_FRAMES_OFFSET_ROW_STRIDE 32u

/**
 * Offset of `FramesHeader::pixel_format`.
 */
#define GARIM_FRAMES_OFFSET_PIXEL_FORMAT 36u

/**
 * Offset of `FramesHeader::host_state`.
 */
#define GARIM_FRAMES_OFFSET_HOST_STATE 40u

/**
 * Offset of `FramesHeader::published`.
 */
#define GARIM_FRAMES_OFFSET_PUBLISHED 44u

/**
 * Offset of `FramesHeader::reserved`.
 */
#define GARIM_FRAMES_OFFSET_RESERVED 48u

/**
 * Offset of `SlotHeader::sequence` in a slot.
 */
#define GARIM_SLOT_OFFSET_SEQUENCE 0u

/**
 * Offset of `SlotHeader::reserved0` in a slot.
 */
#define GARIM_SLOT_OFFSET_RESERVED0 4u

/**
 * Offset of `SlotHeader::stamp` in a slot.
 */
#define GARIM_SLOT_OFFSET_STAMP 8u

/**
 * Offset of `SlotHeader::reserved` in a slot.
 */
#define GARIM_SLOT_OFFSET_RESERVED 16u

/**
 * Offset of `ReadersHeader::magic`.
 */
#define GARIM_READERS_OFFSET_MAGIC 0u

/**
 * Offset of `ReadersHeader::layout_version`.
 */
#define GARIM_READERS_OFFSET_LAYOUT_VERSION 4u

/**
 * Offset of `ReadersHeader::header_size`.
 */
#define GARIM_READERS_OFFSET_HEADER_SIZE 8u

/**
 * Offset of `ReadersHeader::record_count`.
 */
#define GARIM_READERS_OFFSET_RECORD_COUNT 12u

/**
 * Offset of `ReadersHeader::record_size`.
 */
#define GARIM_READERS_OFFSET_RECORD_SIZE 16u

/**
 * Offset of `ReadersHeader::host_beat`.
 */
#define GARIM_READERS_OFFSET_HOST_BEAT 20u

/**
 * Offset of `ReadersHeader::reserved`.
 */
#define GARIM_READERS_OFFSET_RESERVED 24u

/**
 * Offset of `ReaderRecord::token` in a record.
 */
#define GARIM_RECORD_OFFSET_TOKEN 0u

/**
 * Offset of `ReaderRecord::heartbeat` in a record.
 */
#define GARIM_RECORD_OFFSET_HEARTBEAT 4u

/**
 * The header at offset 0 of `Frames`. `host_state` and `published` are
 * shared while they change and are accessed atomically; the struct itself
 * only declares the layout.
 */
typedef struct GARIM_FramesHeader {
  /**
   * `FRAMES_MAGIC`.
   */
  uint32_t magic;
  /**
   * `LAYOUT_VERSION`.
   */
  uint32_t layout_version;
  /**
   * `FRAMES_HEADER_SIZE`.
   */
  uint32_t header_size;
  /**
   * `SLOT_COUNT`.
   */
  uint32_t slot_count;
  /**
   * `SLOT_SIZE`.
   */
  uint32_t slot_size;
  /**
   * `SLOT_HEADER_SIZE`.
   */
  uint32_t slot_header_size;
  /**
   * `WIDTH`.
   */
  uint32_t width;
  /**
   * `HEIGHT`.
   */
  uint32_t height;
  /**
   * `ROW_STRIDE`.
   */
  uint32_t row_stride;
  /**
   * `PIXEL_FORMAT_BGRA`.
   */
  uint32_t pixel_format;
  /**
   * `HOST_STARTING`, `HOST_RUNNING` or `HOST_STOPPING`.
   */
  uint32_t host_state;
  /**
   * The newest published value, even; its slot is (value / 2) mod 3.
   */
  uint32_t published;
  /**
   * Zero.
   */
  uint32_t reserved[4];
} GARIM_FramesHeader;

/**
 * The header at the start of every slot, followed by the pixels.
 */
typedef struct GARIM_SlotHeader {
  /**
   * Odd while the slot is written, then the published value it holds.
   */
  uint32_t sequence;
  /**
   * Zero.
   */
  uint32_t reserved0;
  /**
   * `QueryPerformanceCounter` at publication; written while `sequence`
   * is odd and read only between the reader's two sequence checks, so it
   * needs no atomic access.
   */
  uint64_t stamp;
  /**
   * Zero.
   */
  uint32_t reserved[12];
} GARIM_SlotHeader;

/**
 * The header at offset 0 of `Readers`.
 */
typedef struct GARIM_ReadersHeader {
  /**
   * `READERS_MAGIC`.
   */
  uint32_t magic;
  /**
   * `LAYOUT_VERSION`.
   */
  uint32_t layout_version;
  /**
   * `READERS_HEADER_SIZE`.
   */
  uint32_t header_size;
  /**
   * `RECORD_COUNT`.
   */
  uint32_t record_count;
  /**
   * `RECORD_SIZE`.
   */
  uint32_t record_size;
  /**
   * The host's beat: counted up, wrapping, at every wake-up of the
   * host's reader watch while it lives, zero at creation. A reader
   * compares it for change only, on its own clock; it is not an
   * identity field and no check looks at its value.
   */
  uint32_t host_beat;
  /**
   * Zero.
   */
  uint32_t reserved[2];
} GARIM_ReadersHeader;

/**
 * One reader's record; record i starts at `READERS_HEADER_SIZE + i *
 * RECORD_SIZE`.
 */
typedef struct GARIM_ReaderRecord {
  /**
   * The claiming filter's random nonzero token, never derived from a
   * process id or anything else that names the reader (ADR-0010); 0 when
   * free.
   */
  uint32_t token;
  /**
   * Counted up by the filter on every tick while it streams.
   */
  uint32_t heartbeat;
} GARIM_ReaderRecord;

#ifdef __cplusplus
static_assert(sizeof(GARIM_FramesHeader) == GARIM_FRAMES_HEADER_SIZE,
              "FramesHeader size");
static_assert(offsetof(GARIM_FramesHeader, magic) == GARIM_FRAMES_OFFSET_MAGIC,
              "magic");
static_assert(offsetof(GARIM_FramesHeader, layout_version) ==
                  GARIM_FRAMES_OFFSET_LAYOUT_VERSION,
              "layout_version");
static_assert(offsetof(GARIM_FramesHeader, header_size) ==
                  GARIM_FRAMES_OFFSET_HEADER_SIZE,
              "header_size");
static_assert(offsetof(GARIM_FramesHeader, slot_count) ==
                  GARIM_FRAMES_OFFSET_SLOT_COUNT,
              "slot_count");
static_assert(offsetof(GARIM_FramesHeader, slot_size) ==
                  GARIM_FRAMES_OFFSET_SLOT_SIZE,
              "slot_size");
static_assert(offsetof(GARIM_FramesHeader, slot_header_size) ==
                  GARIM_FRAMES_OFFSET_SLOT_HEADER_SIZE,
              "slot_header_size");
static_assert(offsetof(GARIM_FramesHeader, width) == GARIM_FRAMES_OFFSET_WIDTH,
              "width");
static_assert(offsetof(GARIM_FramesHeader, height) ==
                  GARIM_FRAMES_OFFSET_HEIGHT,
              "height");
static_assert(offsetof(GARIM_FramesHeader, row_stride) ==
                  GARIM_FRAMES_OFFSET_ROW_STRIDE,
              "row_stride");
static_assert(offsetof(GARIM_FramesHeader, pixel_format) ==
                  GARIM_FRAMES_OFFSET_PIXEL_FORMAT,
              "pixel_format");
static_assert(offsetof(GARIM_FramesHeader, host_state) ==
                  GARIM_FRAMES_OFFSET_HOST_STATE,
              "host_state");
static_assert(offsetof(GARIM_FramesHeader, published) ==
                  GARIM_FRAMES_OFFSET_PUBLISHED,
              "published");
static_assert(offsetof(GARIM_FramesHeader, reserved) ==
                  GARIM_FRAMES_OFFSET_RESERVED,
              "reserved");
static_assert(sizeof(GARIM_SlotHeader) == GARIM_SLOT_HEADER_SIZE,
              "SlotHeader size");
static_assert(offsetof(GARIM_SlotHeader, sequence) ==
                  GARIM_SLOT_OFFSET_SEQUENCE,
              "sequence");
static_assert(offsetof(GARIM_SlotHeader, reserved0) ==
                  GARIM_SLOT_OFFSET_RESERVED0,
              "reserved0");
static_assert(offsetof(GARIM_SlotHeader, stamp) == GARIM_SLOT_OFFSET_STAMP,
              "stamp");
static_assert(offsetof(GARIM_SlotHeader, reserved) ==
                  GARIM_SLOT_OFFSET_RESERVED,
              "slot reserved");
static_assert(sizeof(GARIM_ReadersHeader) == GARIM_READERS_HEADER_SIZE,
              "ReadersHeader size");
static_assert(offsetof(GARIM_ReadersHeader, magic) ==
                  GARIM_READERS_OFFSET_MAGIC,
              "readers magic");
static_assert(offsetof(GARIM_ReadersHeader, layout_version) ==
                  GARIM_READERS_OFFSET_LAYOUT_VERSION,
              "readers layout_version");
static_assert(offsetof(GARIM_ReadersHeader, header_size) ==
                  GARIM_READERS_OFFSET_HEADER_SIZE,
              "readers header_size");
static_assert(offsetof(GARIM_ReadersHeader, record_count) ==
                  GARIM_READERS_OFFSET_RECORD_COUNT,
              "record_count");
static_assert(offsetof(GARIM_ReadersHeader, record_size) ==
                  GARIM_READERS_OFFSET_RECORD_SIZE,
              "record_size");
static_assert(offsetof(GARIM_ReadersHeader, host_beat) ==
                  GARIM_READERS_OFFSET_HOST_BEAT,
              "host_beat");
static_assert(offsetof(GARIM_ReadersHeader, reserved) ==
                  GARIM_READERS_OFFSET_RESERVED,
              "readers reserved");
static_assert(sizeof(GARIM_ReaderRecord) == GARIM_RECORD_SIZE,
              "ReaderRecord size");
static_assert(offsetof(GARIM_ReaderRecord, token) == GARIM_RECORD_OFFSET_TOKEN,
              "token");
static_assert(offsetof(GARIM_ReaderRecord, heartbeat) ==
                  GARIM_RECORD_OFFSET_HEARTBEAT,
              "heartbeat");
static_assert(GARIM_ROW_STRIDE == GARIM_WIDTH * 4u, "row stride");
static_assert(GARIM_SLOT_SIZE ==
                  GARIM_SLOT_HEADER_SIZE + GARIM_HEIGHT * GARIM_ROW_STRIDE,
              "slot size");
static_assert(GARIM_FRAMES_SECTION_SIZE ==
                  GARIM_FRAMES_HEADER_SIZE +
                      1ull * GARIM_SLOT_COUNT * GARIM_SLOT_SIZE,
              "frames section size");
static_assert(GARIM_READERS_SECTION_SIZE ==
                  GARIM_READERS_HEADER_SIZE +
                      1ull * GARIM_RECORD_COUNT * GARIM_RECORD_SIZE,
              "readers section size");
#endif
