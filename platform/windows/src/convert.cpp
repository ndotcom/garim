// SPDX-License-Identifier: GPL-3.0-or-later
//
// The coefficients' sums of absolute values keep every result in range
// for 8-bit inputs without a clamp: Y in 16..235 and Cb, Cr in 16..240
// (results_stay_in_video_range checks the cube's corners and edges).
//
// `>>` on a negative int (the chroma sums) is implementation-defined in
// C++17; MSVC shifts arithmetically, which is the floor the formula
// means. known_colours_convert_by_the_formula pins it on every target.

#include "convert.h"

#include "garim_transport.h"

#include <cstring>

namespace garim {

namespace {

#include "not_running_picture.inc"

static_assert(kPictureX % 2 == 0 && kPictureY % 2 == 0 &&
              kPictureWidth % 2 == 0 && kPictureHeight % 2 == 0);
static_assert(kPictureX >= 0 && kPictureY >= 0 &&
              kPictureX + kPictureWidth <= kWidth &&
              kPictureY + kPictureHeight <= kHeight);
static_assert(sizeof(kPictureBgra) ==
              static_cast<size_t>(kPictureWidth) * kPictureHeight * 4);

constexpr PictureRegion kNotRunning{kPictureX, kPictureY, kPictureWidth,
                                    kPictureHeight, kPictureBgra};

constexpr size_t kLuma = static_cast<size_t>(kWidth) * kHeight;
constexpr size_t kChromaWidth = kWidth / 2;
constexpr size_t kChromaPlane = kChromaWidth * (kHeight / 2);

struct Rgb {
  int r;
  int g;
  int b;
};

Rgb rgb_at(const uint8_t *pixel) noexcept {
  return {pixel[2], pixel[1], pixel[0]};
}

// The rounded average of four pixels (a 2x2 block).
Rgb average4(const uint8_t *a, const uint8_t *b, const uint8_t *c,
             const uint8_t *d) noexcept {
  return {(a[2] + b[2] + c[2] + d[2] + 2) >> 2,
          (a[1] + b[1] + c[1] + d[1] + 2) >> 2,
          (a[0] + b[0] + c[0] + d[0] + 2) >> 2};
}

// The rounded average of two pixels (a YUY2 pair).
Rgb average2(const uint8_t *a, const uint8_t *b) noexcept {
  return {(a[2] + b[2] + 1) >> 1, (a[1] + b[1] + 1) >> 1,
          (a[0] + b[0] + 1) >> 1};
}

uint8_t luma_at(const uint8_t *pixel) noexcept {
  const Rgb p = rgb_at(pixel);
  return luma_of(p.r, p.g, p.b);
}

// I420 (U plane, then V plane) or NV12 (one interleaved plane, U first).
void convert_planar(bool interleaved, const uint8_t *bgra,
                    uint8_t *dst) noexcept {
  uint8_t *chroma = dst + kLuma;
  for (size_t ry = 0; ry < kHeight / 2; ++ry) {
    const uint8_t *top = bgra + 2 * ry * GARIM_ROW_STRIDE;
    const uint8_t *bottom = top + GARIM_ROW_STRIDE;
    uint8_t *y_top = dst + 2 * ry * kWidth;
    uint8_t *y_bottom = y_top + kWidth;
    for (size_t cx = 0; cx < kChromaWidth; ++cx) {
      const uint8_t *a = top + 8 * cx;
      const uint8_t *b = a + 4;
      const uint8_t *c = bottom + 8 * cx;
      const uint8_t *d = c + 4;
      y_top[2 * cx] = luma_at(a);
      y_top[2 * cx + 1] = luma_at(b);
      y_bottom[2 * cx] = luma_at(c);
      y_bottom[2 * cx + 1] = luma_at(d);
      const Rgb m = average4(a, b, c, d);
      if (interleaved) {
        chroma[ry * kWidth + 2 * cx] = cb_of(m.r, m.g, m.b);
        chroma[ry * kWidth + 2 * cx + 1] = cr_of(m.r, m.g, m.b);
      } else {
        chroma[ry * kChromaWidth + cx] = cb_of(m.r, m.g, m.b);
        chroma[kChromaPlane + ry * kChromaWidth + cx] = cr_of(m.r, m.g, m.b);
      }
    }
  }
}

// YUY2: Y0 U Y1 V per pixel pair.
void convert_yuy2(const uint8_t *bgra, uint8_t *dst) noexcept {
  for (size_t y = 0; y < kHeight; ++y) {
    const uint8_t *row = bgra + y * GARIM_ROW_STRIDE;
    uint8_t *out = dst + y * kWidth * 2;
    for (size_t cx = 0; cx < kChromaWidth; ++cx) {
      const uint8_t *a = row + 8 * cx;
      const uint8_t *b = a + 4;
      const Rgb m = average2(a, b);
      out[4 * cx] = luma_at(a);
      out[4 * cx + 1] = cb_of(m.r, m.g, m.b);
      out[4 * cx + 2] = luma_at(b);
      out[4 * cx + 3] = cr_of(m.r, m.g, m.b);
    }
  }
}

// Writes the conversion of `region`'s pixels at their place in the frame and
// nothing else. The region's sides are even, so every 2x2 block and pixel
// pair it covers lies wholly inside it and comes out as convert_bgra would
// give it for the whole picture.
void convert_region(Format format, const PictureRegion &region,
                    uint8_t *dst) noexcept {
  const size_t stride = static_cast<size_t>(region.width) * 4;
  const size_t x0 = static_cast<size_t>(region.x);
  const size_t y0 = static_cast<size_t>(region.y);
  const size_t pairs = static_cast<size_t>(region.width) / 2;
  if (format == Format::YUY2) {
    for (size_t row = 0; row < static_cast<size_t>(region.height); ++row) {
      const uint8_t *src = region.bgra + row * stride;
      uint8_t *out = dst + (y0 + row) * kWidth * 2 + x0 * 2;
      for (size_t p = 0; p < pairs; ++p) {
        const uint8_t *a = src + 8 * p;
        const uint8_t *b = a + 4;
        const Rgb m = average2(a, b);
        out[4 * p] = luma_at(a);
        out[4 * p + 1] = cb_of(m.r, m.g, m.b);
        out[4 * p + 2] = luma_at(b);
        out[4 * p + 3] = cr_of(m.r, m.g, m.b);
      }
    }
    return;
  }
  uint8_t *chroma = dst + kLuma;
  for (size_t by = 0; by < static_cast<size_t>(region.height) / 2; ++by) {
    const uint8_t *top = region.bgra + 2 * by * stride;
    const uint8_t *bottom = top + stride;
    uint8_t *y_top = dst + (y0 + 2 * by) * kWidth + x0;
    uint8_t *y_bottom = y_top + kWidth;
    const size_t cy = y0 / 2 + by;
    for (size_t bx = 0; bx < pairs; ++bx) {
      const uint8_t *a = top + 8 * bx;
      const uint8_t *b = a + 4;
      const uint8_t *c = bottom + 8 * bx;
      const uint8_t *d = c + 4;
      y_top[2 * bx] = luma_at(a);
      y_top[2 * bx + 1] = luma_at(b);
      y_bottom[2 * bx] = luma_at(c);
      y_bottom[2 * bx + 1] = luma_at(d);
      const Rgb m = average4(a, b, c, d);
      const size_t cx = x0 / 2 + bx;
      if (format == Format::NV12) {
        chroma[cy * kWidth + 2 * cx] = cb_of(m.r, m.g, m.b);
        chroma[cy * kWidth + 2 * cx + 1] = cr_of(m.r, m.g, m.b);
      } else {
        chroma[cy * kChromaWidth + cx] = cb_of(m.r, m.g, m.b);
        chroma[kChromaPlane + cy * kChromaWidth + cx] = cr_of(m.r, m.g, m.b);
      }
    }
  }
}

} // namespace

uint8_t luma_of(int r, int g, int b) noexcept {
  return static_cast<uint8_t>(((66 * r + 129 * g + 25 * b + 128) >> 8) + 16);
}

uint8_t cb_of(int r, int g, int b) noexcept {
  return static_cast<uint8_t>(((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128);
}

uint8_t cr_of(int r, int g, int b) noexcept {
  return static_cast<uint8_t>(((112 * r - 94 * g - 18 * b + 128) >> 8) + 128);
}

void convert_bgra(Format format, const uint8_t *bgra, uint8_t *dst) noexcept {
  if (format == Format::YUY2) {
    convert_yuy2(bgra, dst);
  } else {
    convert_planar(format == Format::NV12, bgra, dst);
  }
}

void fill_neutral(Format format, uint8_t *dst) noexcept {
  const int r = kNeutralBgra[2];
  const int g = kNeutralBgra[1];
  const int b = kNeutralBgra[0];
  const uint8_t y = luma_of(r, g, b);
  const uint8_t cb = cb_of(r, g, b);
  const uint8_t cr = cr_of(r, g, b);
  if (format == Format::YUY2) {
    for (size_t i = 0; i < kLuma / 2; ++i) {
      dst[4 * i] = y;
      dst[4 * i + 1] = cb;
      dst[4 * i + 2] = y;
      dst[4 * i + 3] = cr;
    }
    return;
  }
  std::memset(dst, y, kLuma);
  if (format == Format::I420) {
    std::memset(dst + kLuma, cb, kChromaPlane);
    std::memset(dst + kLuma + kChromaPlane, cr, kChromaPlane);
    return;
  }
  for (size_t i = 0; i < kChromaPlane; ++i) {
    dst[kLuma + 2 * i] = cb;
    dst[kLuma + 2 * i + 1] = cr;
  }
}

const PictureRegion &not_running_region() noexcept { return kNotRunning; }

void draw_not_running(Format format, uint8_t *dst) noexcept {
  fill_neutral(format, dst);
  convert_region(format, kNotRunning, dst);
}

} // namespace garim
