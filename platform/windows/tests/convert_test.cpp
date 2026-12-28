// SPDX-License-Identifier: GPL-3.0-or-later
//
// BGRA to I420, YUY2 and NV12 by ADR-0017's one output conversion rule:
// known colours against hand-computed values, the block averages, every
// byte written, the planes where the media type puts them, and the
// neutral fill; the "Garim is not running" picture drawn over the neutral
// frame, and its embedded pixels pinned.

#include "check.h"
#include "convert.h"
#include "garim_transport.h"
#include "media_types.h"

#include <windows.h>

#include <bcrypt.h>

#include <cstring>
#include <vector>

using namespace garim;

namespace {

constexpr size_t kLuma = static_cast<size_t>(kWidth) * kHeight;
constexpr size_t kChroma = kLuma / 4;

struct Colour {
  uint8_t r, g, b;
  uint8_t y, cb, cr; // by the formula, worked out by hand
};

// The negative chroma sums (red's Cb, green's, blue's Cr ...) floor: an
// implementation that rounds a negative shift toward zero is one off.
constexpr Colour kColours[] = {
    {0, 0, 0, 16, 128, 128},        {255, 255, 255, 235, 128, 128},
    {128, 128, 128, 126, 128, 128}, {255, 0, 0, 82, 90, 240},
    {0, 255, 0, 144, 54, 34},       {0, 0, 255, 41, 240, 110},
    {0, 255, 255, 169, 166, 16},    {255, 0, 255, 107, 202, 222},
    {255, 255, 0, 210, 16, 146},
};

std::vector<uint8_t> picture() {
  return std::vector<uint8_t>(static_cast<size_t>(GARIM_HEIGHT) *
                              GARIM_ROW_STRIDE);
}

void set_pixel(std::vector<uint8_t> &bgra, int x, int y, uint8_t r, uint8_t g,
               uint8_t b, uint8_t a = 0xFF) {
  uint8_t *p = bgra.data() + static_cast<size_t>(y) * GARIM_ROW_STRIDE +
               static_cast<size_t>(x) * 4;
  p[0] = b;
  p[1] = g;
  p[2] = r;
  p[3] = a;
}

void fill(std::vector<uint8_t> &bgra, uint8_t r, uint8_t g, uint8_t b,
          uint8_t a = 0xFF) {
  for (int y = 0; y < kHeight; ++y) {
    for (int x = 0; x < kWidth; ++x) {
      set_pixel(bgra, x, y, r, g, b, a);
    }
  }
}

std::vector<uint8_t> converted(Format format, const std::vector<uint8_t> &bgra,
                               uint8_t sentinel = 0) {
  std::vector<uint8_t> out(info(format).image_size, sentinel);
  convert_bgra(format, bgra.data(), out.data());
  return out;
}

// Y, Cb and Cr of luma pixel (x, y) in a converted picture.
void sample_at(Format format, const std::vector<uint8_t> &out, int x, int y,
               uint8_t &luma, uint8_t &cb, uint8_t &cr) {
  const size_t c = static_cast<size_t>(x / 2);
  if (format == Format::YUY2) {
    const size_t row = static_cast<size_t>(y) * kWidth * 2;
    luma = out[row + static_cast<size_t>(x) * 2];
    cb = out[row + c * 4 + 1];
    cr = out[row + c * 4 + 3];
    return;
  }
  luma = out[static_cast<size_t>(y) * kWidth + static_cast<size_t>(x)];
  if (format == Format::I420) {
    const size_t at = static_cast<size_t>(y / 2) * (kWidth / 2) + c;
    cb = out[kLuma + at];
    cr = out[kLuma + kChroma + at];
  } else {
    const size_t at = kLuma + static_cast<size_t>(y / 2) * kWidth + 2 * c;
    cb = out[at];
    cr = out[at + 1];
  }
}

void known_colours_convert_by_the_formula() {
  std::vector<uint8_t> bgra = picture();
  for (const Colour &colour : kColours) {
    CHECK(luma_of(colour.r, colour.g, colour.b) == colour.y);
    CHECK(cb_of(colour.r, colour.g, colour.b) == colour.cb);
    CHECK(cr_of(colour.r, colour.g, colour.b) == colour.cr);
    fill(bgra, colour.r, colour.g, colour.b);
    for (const FormatInfo &entry : kFormats) {
      const std::vector<uint8_t> out = converted(entry.format, bgra);
      for (const int at : {0, 1, 333, 1279}) {
        uint8_t y = 0, cb = 0, cr = 0;
        sample_at(entry.format, out, at, at % kHeight, y, cb, cr);
        CHECK(y == colour.y && cb == colour.cb && cr == colour.cr);
      }
    }
  }
}

// Into a buffer of 0x00 and one of 0xFF: the same bytes, so none was left.
void every_byte_of_the_picture_is_written() {
  std::vector<uint8_t> bgra = picture();
  for (int y = 0; y < kHeight; ++y) {
    for (int x = 0; x < kWidth; ++x) {
      set_pixel(bgra, x, y, static_cast<uint8_t>(x), static_cast<uint8_t>(y),
                static_cast<uint8_t>(x + y));
    }
  }
  for (const FormatInfo &entry : kFormats) {
    CHECK(converted(entry.format, bgra, 0x00) ==
          converted(entry.format, bgra, 0xFF));
    std::vector<uint8_t> zero(entry.image_size, 0x00);
    std::vector<uint8_t> full(entry.image_size, 0xFF);
    fill_neutral(entry.format, zero.data());
    fill_neutral(entry.format, full.data());
    CHECK(zero == full);
  }
}

// One 2x2 block of four colours: chroma from the rounded average RGB of the
// block for I420 and NV12, of each pair for YUY2.
void chroma_is_the_rounded_block_average() {
  std::vector<uint8_t> bgra = picture();
  set_pixel(bgra, 0, 0, 200, 10, 50);
  set_pixel(bgra, 1, 0, 101, 30, 60);
  set_pixel(bgra, 0, 1, 0, 255, 70);
  set_pixel(bgra, 1, 1, 50, 0, 81);
  // (200+101+0+50+2)>>2 = 88, (10+30+255+0+2)>>2 = 74, (50+60+70+81+2)>>2
  // = 65; the pair of row 0: (200+101+1)>>1 = 151, 20, 55.
  for (const Format format : {Format::I420, Format::NV12}) {
    uint8_t y = 0, cb = 0, cr = 0;
    sample_at(format, converted(format, bgra), 0, 0, y, cb, cr);
    CHECK(y == luma_of(200, 10, 50));
    CHECK(cb == cb_of(88, 74, 65) && cr == cr_of(88, 74, 65));
  }
  uint8_t y = 0, cb = 0, cr = 0;
  const std::vector<uint8_t> yuy2 = converted(Format::YUY2, bgra);
  sample_at(Format::YUY2, yuy2, 1, 0, y, cb, cr);
  CHECK(y == luma_of(101, 30, 60));
  CHECK(cb == cb_of(151, 20, 55) && cr == cr_of(151, 20, 55));
  sample_at(Format::YUY2, yuy2, 0, 1, y, cb, cr);
  CHECK(cb == cb_of(25, 128, 76) && cr == cr_of(25, 128, 76));
}

void alpha_is_ignored() {
  std::vector<uint8_t> opaque = picture();
  std::vector<uint8_t> clear = picture();
  fill(opaque, 30, 140, 220, 0xFF);
  fill(clear, 30, 140, 220, 0x00);
  for (const FormatInfo &entry : kFormats) {
    CHECK(converted(entry.format, opaque) == converted(entry.format, clear));
  }
}

void the_neutral_fill_equals_the_conversion_of_the_neutral_picture() {
  std::vector<uint8_t> bgra = picture();
  fill(bgra, kNeutralBgra[2], kNeutralBgra[1], kNeutralBgra[0],
       kNeutralBgra[3]);
  for (const FormatInfo &entry : kFormats) {
    std::vector<uint8_t> neutral(entry.image_size, 0xA5);
    fill_neutral(entry.format, neutral.data());
    CHECK(neutral == converted(entry.format, bgra));
  }
}

// The corners and edges of the RGB cube, where the sums are extreme: Y in
// 16..235, Cb and Cr in 16..240, with no clamp in the conversion.
void results_stay_in_video_range() {
  for (int edge = 0; edge < 12 * 256; ++edge) {
    const int t = edge % 256;
    const int axis = edge / 256 % 3; // the channel that runs along the edge
    const int corner = edge / 768;   // the other two at 0 or 255
    int rgb[3] = {0, 0, 0};
    rgb[axis] = t;
    rgb[(axis + 1) % 3] = (corner & 1) ? 255 : 0;
    rgb[(axis + 2) % 3] = (corner & 2) ? 255 : 0;
    const uint8_t y = luma_of(rgb[0], rgb[1], rgb[2]);
    const uint8_t cb = cb_of(rgb[0], rgb[1], rgb[2]);
    const uint8_t cr = cr_of(rgb[0], rgb[1], rgb[2]);
    CHECK(y >= 16 && y <= 235);
    CHECK(cb >= 16 && cb <= 240);
    CHECK(cr >= 16 && cr <= 240);
  }
}

// Four quadrants (red, green / blue, white) read at literal offsets.
void the_three_formats_place_planes_where_the_media_type_says() {
  std::vector<uint8_t> bgra = picture();
  for (int y = 0; y < kHeight; ++y) {
    for (int x = 0; x < kWidth; ++x) {
      const bool right = x >= kWidth / 2;
      const bool bottom = y >= kHeight / 2;
      if (!bottom) {
        set_pixel(bgra, x, y, right ? 0 : 255, right ? 255 : 0, 0);
      } else {
        set_pixel(bgra, x, y, right ? 255 : 0, right ? 255 : 0, 255);
      }
    }
  }
  const std::vector<uint8_t> i420 = converted(Format::I420, bgra);
  CHECK(i420[0] == 82 && i420[1279] == 144 && i420[719 * 1280] == 41 &&
        i420[719 * 1280 + 1279] == 235);
  CHECK(i420[921600] == 90 && i420[921600 + 639] == 54);    // U
  CHECK(i420[1152000] == 240 && i420[1152000 + 639] == 34); // V
  CHECK(i420[1152000 + 359 * 640] == 110);                  // V, blue
  const std::vector<uint8_t> nv12 = converted(Format::NV12, bgra);
  CHECK(nv12[0] == 82 && nv12[1279] == 144);
  CHECK(nv12[921600] == 90 && nv12[921601] == 240);
  CHECK(nv12[921600 + 1278] == 54 && nv12[921600 + 1279] == 34);
  CHECK(nv12[921600 + 359 * 1280] == 240 &&
        nv12[921600 + 359 * 1280 + 1] == 110);
  const std::vector<uint8_t> yuy2 = converted(Format::YUY2, bgra);
  CHECK(yuy2[0] == 82 && yuy2[1] == 90 && yuy2[2] == 82 && yuy2[3] == 240);
  CHECK(yuy2[2556] == 144 && yuy2[2557] == 54 && yuy2[2559] == 34);
  const size_t last = 719 * 2560;
  CHECK(yuy2[last] == 41 && yuy2[last + 1] == 240 && yuy2[last + 3] == 110);
}

// The region's bytes copied into a neutral BGRA picture at their place.
std::vector<uint8_t> neutral_with_region() {
  std::vector<uint8_t> bgra = picture();
  fill(bgra, kNeutralBgra[2], kNeutralBgra[1], kNeutralBgra[0],
       kNeutralBgra[3]);
  const PictureRegion &region = not_running_region();
  const size_t row_bytes = static_cast<size_t>(region.width) * 4;
  for (int row = 0; row < region.height; ++row) {
    std::memcpy(bgra.data() +
                    static_cast<size_t>(region.y + row) * GARIM_ROW_STRIDE +
                    static_cast<size_t>(region.x) * 4,
                region.bgra + static_cast<size_t>(row) * row_bytes, row_bytes);
  }
  return bgra;
}

std::vector<uint8_t> drawn(Format format, uint8_t sentinel = 0) {
  std::vector<uint8_t> out(info(format).image_size, sentinel);
  draw_not_running(format, out.data());
  return out;
}

std::vector<uint8_t> neutral_frame(Format format) {
  std::vector<uint8_t> out(info(format).image_size, 0);
  fill_neutral(format, out.data());
  return out;
}

void the_region_is_even_and_inside_the_frame() {
  const PictureRegion &region = not_running_region();
  CHECK(region.bgra != nullptr);
  CHECK(region.x % 2 == 0 && region.y % 2 == 0);
  CHECK(region.width % 2 == 0 && region.height % 2 == 0);
  CHECK(region.x >= 0 && region.y >= 0 && region.width > 0 &&
        region.height > 0);
  CHECK(region.x + region.width <= kWidth);
  CHECK(region.y + region.height <= kHeight);
}

void the_region_converted_over_neutral_equals_the_whole_picture_converted() {
  const std::vector<uint8_t> bgra = neutral_with_region();
  for (const FormatInfo &entry : kFormats) {
    CHECK(drawn(entry.format) == converted(entry.format, bgra));
  }
}

void draw_not_running_writes_every_byte() {
  for (const FormatInfo &entry : kFormats) {
    CHECK(drawn(entry.format, 0x00) == drawn(entry.format, 0xFF));
  }
}

void draw_not_running_leaves_the_corners_neutral() {
  for (const FormatInfo &entry : kFormats) {
    const std::vector<uint8_t> out = drawn(entry.format);
    const std::vector<uint8_t> neutral = neutral_frame(entry.format);
    for (const int x : {0, static_cast<int>(kWidth) - 1}) {
      for (const int y : {0, static_cast<int>(kHeight) - 1}) {
        uint8_t y1 = 0, cb1 = 0, cr1 = 0, y2 = 0, cb2 = 0, cr2 = 0;
        sample_at(entry.format, out, x, y, y1, cb1, cr1);
        sample_at(entry.format, neutral, x, y, y2, cb2, cr2);
        CHECK(y1 == y2 && cb1 == cb2 && cr1 == cr2);
      }
    }
  }
}

void draw_not_running_differs_from_the_neutral_frame() {
  for (const FormatInfo &entry : kFormats) {
    CHECK(drawn(entry.format) != neutral_frame(entry.format));
  }
}

// The SHA-256 of `size` bytes by the system's CNG provider; false when any
// call fails.
bool sha256(const uint8_t *data, size_t size, uint8_t (&digest)[32]) {
  BCRYPT_ALG_HANDLE algorithm = nullptr;
  if (!BCRYPT_SUCCESS(BCryptOpenAlgorithmProvider(
          &algorithm, BCRYPT_SHA256_ALGORITHM, nullptr, 0))) {
    return false;
  }
  const NTSTATUS hashed = BCryptHash(
      algorithm, nullptr, 0, const_cast<PUCHAR>(data), static_cast<ULONG>(size),
      digest, static_cast<ULONG>(sizeof digest));
  const NTSTATUS closed = BCryptCloseAlgorithmProvider(algorithm, 0);
  return BCRYPT_SUCCESS(hashed) && BCRYPT_SUCCESS(closed);
}

// One pixel of the region at frame coordinates, by its R, G and B.
bool region_pixel_is(int x, int y, uint8_t r, uint8_t g, uint8_t b) {
  const PictureRegion &region = not_running_region();
  const uint8_t *p =
      region.bgra +
      (static_cast<size_t>(y - region.y) * region.width + (x - region.x)) * 4;
  return p[0] == b && p[1] == g && p[2] == r && p[3] == 0xFF;
}

// The other tests all read the same array, so a generator that mirrored,
// flipped or swapped the channels of the picture would pass them: these
// values were taken from assets/not-running/not-running.png by two decoders
// that are not the generator. A changed picture changes them on purpose.
void the_embedded_pixels_are_the_pictures() {
  const PictureRegion &region = not_running_region();
  CHECK(region.x == 512 && region.y == 142);
  CHECK(region.width == 256 && region.height == 432);
  constexpr uint8_t kExpected[32] = {
      0xad, 0xf5, 0xd9, 0x7b, 0x9a, 0x64, 0xfa, 0xb1, 0x72, 0xf7, 0x02,
      0xc7, 0x14, 0x1b, 0xa0, 0xbc, 0x31, 0xbd, 0x4f, 0x50, 0x48, 0xbe,
      0x8f, 0x62, 0xff, 0xcc, 0xeb, 0x99, 0x27, 0xa4, 0xa2, 0x32};
  uint8_t digest[32] = {};
  CHECK(sha256(region.bgra,
               static_cast<size_t>(region.width) * region.height * 4, digest));
  CHECK(std::memcmp(digest, kExpected, sizeof digest) == 0);
  CHECK(region_pixel_is(598, 486, 0x17, 0x17, 0x17)); // the glyph's ink
  CHECK(region_pixel_is(540, 300, 254, 127, 27));     // the icon, left
  CHECK(region_pixel_is(739, 300, 253, 101, 11));     // its mirror place
  CHECK(region_pixel_is(512, 142, 0x80, 0x80, 0x80)); // the region's corner
}

} // namespace

int main() {
  RUN(known_colours_convert_by_the_formula);
  RUN(every_byte_of_the_picture_is_written);
  RUN(chroma_is_the_rounded_block_average);
  RUN(alpha_is_ignored);
  RUN(the_neutral_fill_equals_the_conversion_of_the_neutral_picture);
  RUN(results_stay_in_video_range);
  RUN(the_three_formats_place_planes_where_the_media_type_says);
  RUN(the_region_is_even_and_inside_the_frame);
  RUN(the_region_converted_over_neutral_equals_the_whole_picture_converted);
  RUN(draw_not_running_writes_every_byte);
  RUN(draw_not_running_leaves_the_corners_neutral);
  RUN(draw_not_running_differs_from_the_neutral_frame);
  RUN(the_embedded_pixels_are_the_pictures);
  return TEST_EXIT_CODE();
}
