// SPDX-License-Identifier: GPL-3.0-or-later
//
// The formats the camera offers: 1280x720 in I420, YUY2 and NV12, in that
// order, at 30 frames per second by default and down to 1 per second. NV12
// is last: neither browser maps it, but OBS offers it and what Zoom
// negotiates is not known. Every type handed out is a canonical entry of
// this table; a requested type is only ever validated against it, never
// stored as given.
#pragma once

#include <windows.h>

#include <dshow.h>

#include <array>
#include <cstdint>
#include <optional>

namespace garim {

enum class Format { I420, YUY2, NV12 };

inline constexpr LONG kWidth = 1280;
inline constexpr LONG kHeight = 720;
inline constexpr DWORD kPixels = kWidth * kHeight;
inline constexpr REFERENCE_TIME kDefaultInterval = 333333; // 30 fps
inline constexpr REFERENCE_TIME kMinInterval = 333333;
inline constexpr REFERENCE_TIME kMaxInterval = 10000000; // 1 fps

struct FormatInfo {
  Format format;
  GUID subtype; // the FOURCC GUID {fourcc-0000-0010-8000-00AA00389B71}
  DWORD fourcc;
  WORD bit_count;
  DWORD image_size;
};

inline constexpr DWORD fourcc(char a, char b, char c, char d) {
  return static_cast<DWORD>(static_cast<unsigned char>(a)) |
         (static_cast<DWORD>(static_cast<unsigned char>(b)) << 8) |
         (static_cast<DWORD>(static_cast<unsigned char>(c)) << 16) |
         (static_cast<DWORD>(static_cast<unsigned char>(d)) << 24);
}

inline constexpr GUID fourcc_guid(DWORD code) {
  return {
      code, 0x0000, 0x0010, {0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71}};
}

inline constexpr std::array<FormatInfo, 3> kFormats = {{
    {Format::I420, fourcc_guid(fourcc('I', '4', '2', '0')),
     fourcc('I', '4', '2', '0'), 12, kPixels * 3 / 2},
    {Format::YUY2, fourcc_guid(fourcc('Y', 'U', 'Y', '2')),
     fourcc('Y', 'U', 'Y', '2'), 16, kPixels * 2},
    {Format::NV12, fourcc_guid(fourcc('N', 'V', '1', '2')),
     fourcc('N', 'V', '1', '2'), 12, kPixels * 3 / 2},
}};

const FormatInfo &info(Format format) noexcept;

// A type this filter can produce: one table entry at one frame interval.
struct Requested {
  Format format;
  REFERENCE_TIME interval;
};

// Fills `type` and `header` as the canonical table entry at `interval`;
// `type.pbFormat` points at `header`. Nothing is allocated.
void fill_media_type(Format format, REFERENCE_TIME interval,
                     AM_MEDIA_TYPE &type, VIDEOINFOHEADER &header) noexcept;

// The canonical entry in task memory (the structure and its pbFormat), as
// DirectShow callers free it. Null when out of memory.
AM_MEDIA_TYPE *new_media_type(Format format, REFERENCE_TIME interval) noexcept;

// Copies the canonical entry into a caller-owned structure, with pbFormat in
// task memory (ConnectionMediaType). E_OUTOFMEMORY leaves `type` zeroed.
HRESULT copy_media_type(Format format, REFERENCE_TIME interval,
                        AM_MEDIA_TYPE &type) noexcept;

// The table entry and interval a full type asks for, or nothing when the
// type is not one the filter produces: video, a subtype of the table,
// FORMAT_VideoInfo with a header present, 1280x720 with a positive height,
// biCompression equal to the subtype, and an interval of 0 (meaning 30 fps)
// or from 30 down to 1 frame per second.
std::optional<Requested> validate_requested(const AM_MEDIA_TYPE &type) noexcept;

// Whether `type` describes the stream that runs as `format` at `interval`:
// it validates (validate_requested) to that entry and interval, an interval
// of 0 read as the default as at connection, and its rcSource and rcTarget
// are each empty (IsRectEmpty) or the whole picture. Fields that change no
// byte of a sample (bit rates, biSizeImage, the sample-size fields, a larger
// cbFormat) are not compared.
bool describes_stream(const AM_MEDIA_TYPE &type, Format format,
                      REFERENCE_TIME interval) noexcept;

// Whether a partial type (major type, subtype or format type GUID_NULL as
// wildcards) admits a table entry, for IPin::Connect.
bool partial_type_admits(const AM_MEDIA_TYPE &partial, Format format) noexcept;

// The capabilities of one table entry for IAMStreamConfig::GetStreamCaps.
void fill_stream_caps(Format format, VIDEO_STREAM_CONFIG_CAPS &caps) noexcept;

} // namespace garim
