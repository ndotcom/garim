// SPDX-License-Identifier: GPL-3.0-or-later
//
// Every frame is built from two luma rows (plain, and plain plus the bit
// blocks) and the matching 4:2:x chroma rows, made once per frame and copied
// into the sample, so drawing needs no colour conversion and no allocation.

#include "test_picture.h"

#include <algorithm>
#include <cstring>

namespace garim::picture {

namespace {

constexpr int kChromaWidth = kWidth / 2;
constexpr size_t kLumaSize = static_cast<size_t>(kWidth) * kHeight;
constexpr size_t kChromaPlane =
    static_cast<size_t>(kChromaWidth) * (kHeight / 2);
constexpr int kBarRow = 100;
constexpr int kBitRow = kBlockTop + kBlockSide / 2; // 696

int block_x(int bit) noexcept { return kBlockMargin + bit * kBlockPitch; }

bool is_block_row(int y) noexcept {
  return y >= kBlockTop && y < kBlockTop + kBlockSide;
}

// One plain and one block row of luma and of each chroma plane.
struct Rows {
  uint8_t y[2][kWidth];
  uint8_t u[2][kChromaWidth];
  uint8_t v[2][kChromaWidth];
};

// Sets row[from, to) of a row `width` bytes long, clipped to the row.
template <int width>
void fill(uint8_t (&row)[width], int from, int to, uint8_t value) noexcept {
  from = std::clamp(from, 0, width);
  to = std::clamp(to, 0, width);
  if (to > from) {
    std::memset(row + from, value, static_cast<size_t>(to - from));
  }
}

void build_rows(uint64_t index, Rows &rows) noexcept {
  const int bar = bar_x(index);
  // Plain row: background and bar.
  fill(rows.y[0], 0, kWidth, kBackgroundY);
  fill(rows.y[0], bar, bar + kBarWidth, kOnY);
  fill(rows.u[0], 0, kChromaWidth, kNeutralChroma);
  fill(rows.v[0], 0, kChromaWidth, kNeutralChroma);
  fill(rows.u[0], bar / 2, (bar + kBarWidth) / 2, kBarU);
  fill(rows.v[0], bar / 2, (bar + kBarWidth) / 2, kBarV);
  // Block row: the plain row with the bit blocks drawn over it.
  std::memcpy(rows.y[1], rows.y[0], kWidth);
  std::memcpy(rows.u[1], rows.u[0], kChromaWidth);
  std::memcpy(rows.v[1], rows.v[0], kChromaWidth);
  const uint8_t bits = static_cast<uint8_t>(index);
  for (int bit = 0; bit < 8; ++bit) {
    const bool on = (bits & (0x80 >> bit)) != 0;
    const int x = block_x(bit);
    fill(rows.y[1], x, x + kBlockSide, on ? kOnY : kOffY);
    fill(rows.u[1], x / 2, (x + kBlockSide) / 2, on ? kBitU : kNeutralChroma);
    fill(rows.v[1], x / 2, (x + kBlockSide) / 2, on ? kBitV : kNeutralChroma);
  }
}

void draw_planar(Format format, uint8_t *dst, const Rows &rows) noexcept {
  for (int y = 0; y < kHeight; ++y) {
    std::memcpy(dst + static_cast<size_t>(y) * kWidth, rows.y[is_block_row(y)],
                kWidth);
  }
  uint8_t *chroma = dst + kLumaSize;
  for (int r = 0; r < kHeight / 2; ++r) {
    const int kind = is_block_row(2 * r);
    if (format == Format::I420) {
      std::memcpy(chroma + static_cast<size_t>(r) * kChromaWidth, rows.u[kind],
                  kChromaWidth);
      std::memcpy(chroma + kChromaPlane + static_cast<size_t>(r) * kChromaWidth,
                  rows.v[kind], kChromaWidth);
    } else { // NV12: U and V interleaved, U first
      uint8_t *row = chroma + static_cast<size_t>(r) * kWidth;
      for (int c = 0; c < kChromaWidth; ++c) {
        row[2 * c] = rows.u[kind][c];
        row[2 * c + 1] = rows.v[kind][c];
      }
    }
  }
}

void draw_yuy2(uint8_t *dst, const Rows &rows) noexcept {
  for (int y = 0; y < kHeight; ++y) {
    const int kind = is_block_row(y);
    uint8_t *row = dst + static_cast<size_t>(y) * kWidth * 2;
    for (int c = 0; c < kChromaWidth; ++c) {
      row[4 * c] = rows.y[kind][2 * c];
      row[4 * c + 1] = rows.u[kind][c];
      row[4 * c + 2] = rows.y[kind][2 * c + 1];
      row[4 * c + 3] = rows.v[kind][c];
    }
  }
}

// Byte offsets of luma and chroma samples at luma pixel (x, y).
size_t luma_at(Format format, int x, int y) noexcept {
  if (format == Format::YUY2) {
    return static_cast<size_t>(y) * kWidth * 2 + static_cast<size_t>(x) * 2;
  }
  return static_cast<size_t>(y) * kWidth + static_cast<size_t>(x);
}

void chroma_at(Format format, const uint8_t *src, int x, int y, uint8_t &u,
               uint8_t &v) noexcept {
  const size_t c = static_cast<size_t>(x / 2);
  if (format == Format::YUY2) {
    const size_t pair = static_cast<size_t>(y) * kWidth * 2 + c * 4;
    u = src[pair + 1];
    v = src[pair + 3];
  } else if (format == Format::I420) {
    const size_t at = kLumaSize + static_cast<size_t>(y / 2) * kChromaWidth + c;
    u = src[at];
    v = src[at + kChromaPlane];
  } else {
    const size_t at = kLumaSize + static_cast<size_t>(y / 2) * kWidth + 2 * c;
    u = src[at];
    v = src[at + 1];
  }
}

} // namespace

int bar_x(uint64_t index) noexcept {
  // (n * step) mod w == ((n mod w) * step) mod w, without overflow.
  return static_cast<int>(index % kWidth) * kBarStep % kWidth;
}

bool draw(Format format, uint8_t *dst, size_t size, uint64_t index) noexcept {
  if (dst == nullptr || size < info(format).image_size) {
    return false;
  }
  Rows rows;
  build_rows(index, rows);
  if (format == Format::YUY2) {
    draw_yuy2(dst, rows);
  } else {
    draw_planar(format, dst, rows);
  }
  // Any tail beyond the image (a larger buffer) is written too.
  const size_t image = info(format).image_size;
  if (size > image) {
    std::memset(dst + image, kOffY, size - image);
  }
  return true;
}

bool decode(Format format, const uint8_t *src, size_t size,
            Decoded &out) noexcept {
  out = {};
  if (src == nullptr || size < info(format).image_size) {
    return false;
  }
  for (int x = 0; x < kWidth; ++x) {
    if (src[luma_at(format, x, kBarRow)] == kOnY) {
      out.bar_x = x;
      break;
    }
  }
  if (out.bar_x >= 0) {
    chroma_at(format, src, out.bar_x, kBarRow, out.bar_u, out.bar_v);
  }
  for (int bit = 0; bit < 8; ++bit) {
    const int x = block_x(bit) + kBlockSide / 2;
    if (src[luma_at(format, x, kBitRow)] != kOnY) {
      continue;
    }
    out.index = static_cast<uint8_t>(out.index | (0x80 >> bit));
    if (!out.has_set_bit) {
      out.has_set_bit = true;
      chroma_at(format, src, x, kBitRow, out.bit_u, out.bit_v);
    }
  }
  return true;
}

bool chroma_matches(const Decoded &decoded) noexcept {
  return decoded.bar_x >= 0 && decoded.bar_u == kBarU &&
         decoded.bar_v == kBarV &&
         (!decoded.has_set_bit ||
          (decoded.bit_u == kBitU && decoded.bit_v == kBitV));
}

} // namespace garim::picture
