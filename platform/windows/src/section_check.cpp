// SPDX-License-Identifier: GPL-3.0-or-later

#include "section_check.h"

#include "garim_transport.h"

namespace garim {

namespace {

struct Identity {
  uint32_t offset;
  uint32_t value;
  HeaderVerdict fault;
};

// FRAMES_IDENTITY of layout.rs, in its order.
constexpr Identity kFramesIdentity[] = {
    {GARIM_FRAMES_OFFSET_MAGIC, GARIM_FRAMES_MAGIC, HeaderVerdict::Magic},
    {GARIM_FRAMES_OFFSET_LAYOUT_VERSION, GARIM_LAYOUT_VERSION,
     HeaderVerdict::LayoutVersion},
    {GARIM_FRAMES_OFFSET_HEADER_SIZE, GARIM_FRAMES_HEADER_SIZE,
     HeaderVerdict::HeaderSize},
    {GARIM_FRAMES_OFFSET_SLOT_COUNT, GARIM_SLOT_COUNT,
     HeaderVerdict::SlotCount},
    {GARIM_FRAMES_OFFSET_SLOT_SIZE, GARIM_SLOT_SIZE, HeaderVerdict::SlotSize},
    {GARIM_FRAMES_OFFSET_SLOT_HEADER_SIZE, GARIM_SLOT_HEADER_SIZE,
     HeaderVerdict::SlotHeaderSize},
    {GARIM_FRAMES_OFFSET_WIDTH, GARIM_WIDTH, HeaderVerdict::Width},
    {GARIM_FRAMES_OFFSET_HEIGHT, GARIM_HEIGHT, HeaderVerdict::Height},
    {GARIM_FRAMES_OFFSET_ROW_STRIDE, GARIM_ROW_STRIDE,
     HeaderVerdict::RowStride},
    {GARIM_FRAMES_OFFSET_PIXEL_FORMAT, GARIM_PIXEL_FORMAT_BGRA,
     HeaderVerdict::PixelFormat},
};

uint32_t read_le32(const uint8_t *bytes) noexcept {
  return static_cast<uint32_t>(bytes[0]) |
         (static_cast<uint32_t>(bytes[1]) << 8) |
         (static_cast<uint32_t>(bytes[2]) << 16) |
         (static_cast<uint32_t>(bytes[3]) << 24);
}

} // namespace

HeaderVerdict check_frames_header(const uint8_t *header, size_t header_len,
                                  uint64_t section_len) noexcept {
  if (header == nullptr || header_len < GARIM_FRAMES_HEADER_SIZE) {
    return HeaderVerdict::TooShort;
  }
  for (const Identity &field : kFramesIdentity) {
    if (read_le32(header + field.offset) != field.value) {
      return field.fault;
    }
  }
  if (section_len < GARIM_FRAMES_SECTION_SIZE) {
    return HeaderVerdict::SectionSize;
  }
  return HeaderVerdict::Accept;
}

const char *verdict_name(HeaderVerdict verdict) noexcept {
  switch (verdict) {
  case HeaderVerdict::Accept:
    return "ok";
  case HeaderVerdict::TooShort:
    return "TooShort";
  case HeaderVerdict::Magic:
    return "Magic";
  case HeaderVerdict::LayoutVersion:
    return "LayoutVersion";
  case HeaderVerdict::HeaderSize:
    return "HeaderSize";
  case HeaderVerdict::SlotCount:
    return "SlotCount";
  case HeaderVerdict::SlotSize:
    return "SlotSize";
  case HeaderVerdict::SlotHeaderSize:
    return "SlotHeaderSize";
  case HeaderVerdict::Width:
    return "Width";
  case HeaderVerdict::Height:
    return "Height";
  case HeaderVerdict::RowStride:
    return "RowStride";
  case HeaderVerdict::PixelFormat:
    return "PixelFormat";
  case HeaderVerdict::SectionSize:
    return "SectionSize";
  }
  return "?";
}

uint64_t limit_ticks(uint64_t frequency) noexcept {
  // Split so the product cannot overflow: whole seconds, then the rest.
  return frequency / 1000 * GARIM_FRESHNESS_LIMIT_MS +
         frequency % 1000 * GARIM_FRESHNESS_LIMIT_MS / 1000;
}

bool is_fresh(uint64_t stamp, uint64_t now, uint64_t limit) noexcept {
  if (stamp > now) {
    return stamp - now <= 1 && limit > 0;
  }
  return now - stamp < limit;
}

} // namespace garim
