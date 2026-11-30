// SPDX-License-Identifier: GPL-3.0-or-later
//
// The synthetic picture the spike's camera sends, with the geometry of spike
// S1's TestPicture.swift so S1's browser page reads it unchanged: a dark grey
// field, a 16 px bar at x = (n mod 1280) * 8 mod 1280, and the low eight bits
// of the frame index n as 32 px blocks at x = 8 + 40 * b (bit 7 leftmost) in
// rows 680 to 711, drawn over the bar.
//
// Video-range values. Luma: background 43, bar and set bit 235, clear bit 16.
// Chroma is 128 except under the bar (U 84, V 255) and under a set bit
// (U 255, V 107), so swapped planes, NV12 read as I420 or a wrong chroma
// offset change what decode() reports. Every edge is a multiple of 8 pixels,
// so 4:2:0 and 4:2:2 subsampling cannot smear it.
#pragma once

#include "media_types.h"

#include <cstddef>
#include <cstdint>

namespace garim::picture {

inline constexpr int kBarWidth = 16;
inline constexpr int kBarStep = 8;
inline constexpr int kBlockSide = 32;
inline constexpr int kBlockPitch = 40;
inline constexpr int kBlockMargin = 8;
inline constexpr int kBlockTop = kHeight - kBlockMargin - kBlockSide; // 680

inline constexpr uint8_t kBackgroundY = 43;
inline constexpr uint8_t kOnY = 235;
inline constexpr uint8_t kOffY = 16;
inline constexpr uint8_t kNeutralChroma = 128;
inline constexpr uint8_t kBarU = 84;
inline constexpr uint8_t kBarV = 255;
inline constexpr uint8_t kBitU = 255;
inline constexpr uint8_t kBitV = 107;

// The bar's left edge in frame `index`.
int bar_x(uint64_t index) noexcept;

// Writes every byte of a `size`-byte sample with frame `index` in `format`.
// Returns false and writes nothing when `size` is smaller than the format's
// image size.
bool draw(Format format, uint8_t *dst, size_t size, uint64_t index) noexcept;

// What a sample shows, read from a few bytes. bar_x is -1 when no bar was
// found in row 100. The block chroma is read at the leftmost set bit and is
// left at 0 when no bit is set.
struct Decoded {
  int bar_x = -1;
  uint8_t index = 0;
  uint8_t bar_u = 0;
  uint8_t bar_v = 0;
  bool has_set_bit = false;
  uint8_t bit_u = 0;
  uint8_t bit_v = 0;
};

// Reads `src` as `format`. False when `size` is smaller than the image.
bool decode(Format format, const uint8_t *src, size_t size,
            Decoded &out) noexcept;

// Whether the chroma decode() read is the one draw() writes.
bool chroma_matches(const Decoded &decoded) noexcept;

} // namespace garim::picture
