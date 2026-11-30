// SPDX-License-Identifier: GPL-3.0-or-later
//
// The synthetic picture in each format: bar position, the frame index in the
// blocks, the chroma marks, and that every byte of the sample is written.

#include "check.h"
#include "media_types.h"
#include "test_picture.h"

#include <cstring>
#include <memory>

using namespace garim;
using namespace garim::picture;

namespace {

constexpr uint8_t kSentinel = 0xCD;

void bar_positions() {
  CHECK(bar_x(0) == 0);
  CHECK(bar_x(1) == 8);
  CHECK(bar_x(159) == 1272);
  CHECK(bar_x(160) == 0); // wraps
  CHECK(bar_x(1280 + 3) == 24);
}

void test_picture_formats() {
  const size_t largest = kWidth * kHeight * 2;
  std::unique_ptr<uint8_t[]> buffer(new uint8_t[largest]);
  for (const FormatInfo &entry : kFormats) {
    const size_t size = entry.image_size;
    CHECK(!draw(entry.format, buffer.get(), size - 1, 0));
    for (uint64_t index : {0ull, 1ull, 159ull, 160ull, 255ull, 256ull + 77}) {
      std::memset(buffer.get(), kSentinel, size);
      CHECK(draw(entry.format, buffer.get(), size, index));
      // Every byte written: none of the values drawn is the sentinel.
      CHECK(std::memchr(buffer.get(), kSentinel, size) == nullptr);
      Decoded d;
      CHECK(decode(entry.format, buffer.get(), size, d));
      CHECK(d.bar_x == bar_x(index));
      CHECK(d.index == static_cast<uint8_t>(index));
      CHECK(d.bar_u == kBarU && d.bar_v == kBarV);
      CHECK(d.has_set_bit == (static_cast<uint8_t>(index) != 0));
      if (d.has_set_bit) {
        CHECK(d.bit_u == kBitU && d.bit_v == kBitV);
      }
      CHECK(chroma_matches(d));
    }
    for (unsigned index = 0; index < 256; ++index) {
      CHECK(draw(entry.format, buffer.get(), size, index));
      Decoded d;
      CHECK(decode(entry.format, buffer.get(), size, d) &&
            d.index == static_cast<uint8_t>(index));
    }
  }
}

// Reading a sample as the wrong format must not look right.
void wrong_layout_is_noticed() {
  const size_t size = kWidth * kHeight * 3 / 2;
  std::unique_ptr<uint8_t[]> buffer(new uint8_t[size]);
  CHECK(draw(Format::NV12, buffer.get(), size, 5));
  Decoded d;
  CHECK(decode(Format::I420, buffer.get(), size, d));
  CHECK(!chroma_matches(d));
  CHECK(draw(Format::I420, buffer.get(), size, 5));
  CHECK(decode(Format::NV12, buffer.get(), size, d));
  CHECK(!chroma_matches(d));
  // I420 with U and V swapped (YV12).
  CHECK(draw(Format::I420, buffer.get(), size, 5));
  const size_t plane = static_cast<size_t>(kWidth / 2) * (kHeight / 2);
  uint8_t *u = buffer.get() + kWidth * kHeight;
  for (size_t i = 0; i < plane; ++i) {
    const uint8_t t = u[i];
    u[i] = u[i + plane];
    u[i + plane] = t;
  }
  CHECK(decode(Format::I420, buffer.get(), size, d));
  CHECK(!chroma_matches(d));
}

} // namespace

int main() {
  RUN(bar_positions);
  RUN(test_picture_formats);
  RUN(wrong_layout_is_noticed);
  return TEST_EXIT_CODE();
}
