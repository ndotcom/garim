// SPDX-License-Identifier: GPL-3.0-or-later
//
// The filter's pure checks on the frames section of ADR-0021: whether a
// header is the layout this filter was built for, and whether a frame's
// stamp is still fresh. No Windows call, so the tests replay the same seed
// corpus the Rust side does.
#pragma once

#include <cstddef>
#include <cstdint>

namespace garim {

// The verdict of garim-vcam's `check_frames_header` (layout.rs), one name
// per `HeaderFault` the frames header can get, in the same order of checks:
// TooShort, then the first identity field that differs in table order, then
// SectionSize. Accept is the Rust `Ok(())` ("ok" in the seed verdicts).
enum class HeaderVerdict {
  Accept,
  TooShort,
  Magic,
  LayoutVersion,
  HeaderSize,
  SlotCount,
  SlotSize,
  SlotHeaderSize,
  Width,
  Height,
  RowStride,
  PixelFormat,
  SectionSize,
};

// Judges `header_len` bytes of a frames header (little-endian fields) and
// the length of the section they came from. The two lengths are separate,
// as in the Rust function: a full header in a section too small for the
// slots is SectionSize, not Accept.
HeaderVerdict check_frames_header(const uint8_t *header, size_t header_len,
                                  uint64_t section_len) noexcept;

// The Rust name of a verdict ("ok" for Accept), for the seed replay.
const char *verdict_name(HeaderVerdict verdict) noexcept;

// A frame's life in QPC counts: frequency * GARIM_FRESHNESS_LIMIT_MS / 1000,
// without overflow for any frequency below 2^54 counts a second.
uint64_t limit_ticks(uint64_t frequency) noexcept;

// Whether a frame stamped `stamp` may be shown at `now` (both QPC counts):
// a stamp more than one count ahead of `now` is discarded (Microsoft gives
// QPC as "± 1 tick" across processors); otherwise its age is
// `now - stamp`, or 0 for a stamp one count ahead, and it is fresh while
// the age is below `limit`. Compared in unsigned counts with that guard, so
// a stamp from the future never wraps into a huge age or a small one.
bool is_fresh(uint64_t stamp, uint64_t now, uint64_t limit) noexcept;

} // namespace garim
