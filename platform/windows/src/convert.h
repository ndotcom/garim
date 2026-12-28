// SPDX-License-Identifier: GPL-3.0-or-later
//
// BGRA 1280x720 (the host's picture, ADR-0017) to the format the consumer
// negotiated, written straight into the sample: I420, YUY2 or NV12, BT.601
// limited range. ADR-0017's one output conversion rule, the same for every
// transport: per pixel Y = ((66R + 129G + 25B + 128) >> 8) + 16, and per
// chroma block, on the rounded average RGB of the block (2x2 for I420 and
// NV12, the pixel pair for YUY2), Cb = ((-38R - 74G + 112B + 128) >> 8) + 128
// and Cr = ((112R - 94G - 18B + 128) >> 8) + 128 (Microsoft, "Recommended
// 8-Bit YUV Formats for Video Rendering"). Alpha is ignored.
#pragma once

#include "media_types.h"

#include <cstdint>

namespace garim {

// garim-core's NEUTRAL_BGRA (frame/neutral.rs), the host's neutral pixel.
inline constexpr uint8_t kNeutralBgra[4] = {0x80, 0x80, 0x80, 0xFF};

// The formula on one RGB value.
uint8_t luma_of(int r, int g, int b) noexcept;
uint8_t cb_of(int r, int g, int b) noexcept;
uint8_t cr_of(int r, int g, int b) noexcept;

// Writes every byte of `format`'s picture (info(format).image_size bytes)
// from `bgra`: 1280x720, GARIM_ROW_STRIDE bytes per row, top row first.
// Scalar, allocates nothing.
void convert_bgra(Format format, const uint8_t *bgra, uint8_t *dst) noexcept;

// Writes every byte of `format`'s picture with the conversion of a picture
// whose every pixel is kNeutralBgra: the neutral frame.
void fill_neutral(Format format, uint8_t *dst) noexcept;

// The part of the "Garim is not running" picture (ADR-0012 rule 1) that is
// not the neutral grey, compiled in from assets/not-running/not-running.png
// by scripts/generate_picture.py: `bgra` holds width*height BGRA pixels,
// rows of width*4 bytes, top row first, placed at x, y in the 1280x720
// frame. x, y, width and height are even and the region lies inside the
// frame, so no 2x2 chroma block and no YUY2 pixel pair straddles its edge.
struct PictureRegion {
  int x, y, width, height;
  const uint8_t *bgra;
};
const PictureRegion &not_running_region() noexcept;

// Writes every byte of `format`'s picture with the "Garim is not running"
// picture: the neutral frame, with the region converted into its place by
// the rule of convert_bgra. Scalar, allocates nothing.
void draw_not_running(Format format, uint8_t *dst) noexcept;

} // namespace garim
