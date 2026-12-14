// SPDX-License-Identifier: GPL-3.0-or-later AND LGPL-2.1-or-later
//
// Written from Microsoft's documentation of AM_MEDIA_TYPE, VIDEOINFOHEADER
// and VIDEO_STREAM_CONFIG_CAPS, except fill_stream_caps, adapted from
// libdshowcapture's OutputPin::GetStreamCaps, source/output-filter.cpp
// (https://github.com/obsproject/libdshowcapture, commit
// 8878638324393815512f802640b0d5ce940161f1), whose header reads:
//
//   Copyright (C) 2023 Lain Bailey <lain@obsproject.com>
//
//   This library is free software; you can redistribute it and/or
//   modify it under the terms of the GNU Lesser General Public
//   License as published by the Free Software Foundation; either
//   version 2.1 of the License, or (at your option) any later version.
//
//   This library is distributed in the hope that it will be useful,
//   but WITHOUT ANY WARRANTY; without even the implied warranty of
//   MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU
//   Lesser General Public License for more details.
//
//   You should have received a copy of the GNU Lesser General Public
//   License along with this library; if not, write to the Free Software
//   Foundation, Inc., 51 Franklin Street, Fifth Floor, Boston, MA  02110-1301
//   USA
//
// That is LGPL-2.1-or-later; the licence text, that repository's COPYING
// file at that commit, is platform/windows/LICENSES/LGPL-2.1-or-later.txt.
// Listed in THIRD_PARTY.md.
//
// Garim takes the adapted code under version 3 of the GNU Lesser General
// Public License, as "any later version" allows, and conveys it in this
// GPL-3.0-or-later program with none of that version's additional
// permissions (GPL-3.0 section 7); version 3's text is
// platform/windows/LICENSES/LGPL-3.0-or-later.txt.
//
// Adapted for Garim on 2026-11-30.

#include "media_types.h"

#include <uuids.h>

namespace garim {

namespace {

// At the whole number of frames per second nearest to the interval, so 30
// fps gives image size * 8 * 30 although 333333 is not exactly 1/30 s.
DWORD bits_per_second(const FormatInfo &entry,
                      REFERENCE_TIME interval) noexcept {
  const REFERENCE_TIME fps = (10000000 + interval / 2) / interval;
  return static_cast<DWORD>(entry.image_size * 8 * fps);
}

} // namespace

const FormatInfo &info(Format format) noexcept {
  for (const FormatInfo &entry : kFormats) {
    if (entry.format == format) {
      return entry;
    }
  }
  return kFormats[0]; // unreachable: every Format is in the table
}

void fill_media_type(Format format, REFERENCE_TIME interval,
                     AM_MEDIA_TYPE &type, VIDEOINFOHEADER &header) noexcept {
  const FormatInfo &entry = info(format);
  if (interval == 0) {
    interval = kDefaultInterval;
  }
  header = {};
  header.rcSource = {0, 0, kWidth, kHeight};
  header.rcTarget = header.rcSource;
  header.dwBitRate = bits_per_second(entry, interval);
  header.dwBitErrorRate = 0;
  header.AvgTimePerFrame = interval;
  header.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
  header.bmiHeader.biWidth = kWidth;
  header.bmiHeader.biHeight = kHeight; // positive: YUV is top-down anyway
  header.bmiHeader.biPlanes = 1;
  header.bmiHeader.biBitCount = entry.bit_count;
  header.bmiHeader.biCompression = entry.fourcc;
  header.bmiHeader.biSizeImage = entry.image_size;

  type = {};
  type.majortype = MEDIATYPE_Video;
  type.subtype = entry.subtype;
  type.bFixedSizeSamples = TRUE;
  type.bTemporalCompression = FALSE;
  type.lSampleSize = entry.image_size;
  type.formattype = FORMAT_VideoInfo;
  type.pUnk = nullptr;
  type.cbFormat = sizeof(VIDEOINFOHEADER);
  type.pbFormat = reinterpret_cast<BYTE *>(&header);
}

HRESULT copy_media_type(Format format, REFERENCE_TIME interval,
                        AM_MEDIA_TYPE &type) noexcept {
  type = {};
  auto *header =
      static_cast<VIDEOINFOHEADER *>(CoTaskMemAlloc(sizeof(VIDEOINFOHEADER)));
  if (header == nullptr) {
    return E_OUTOFMEMORY;
  }
  fill_media_type(format, interval, type, *header);
  return S_OK;
}

AM_MEDIA_TYPE *new_media_type(Format format, REFERENCE_TIME interval) noexcept {
  auto *type =
      static_cast<AM_MEDIA_TYPE *>(CoTaskMemAlloc(sizeof(AM_MEDIA_TYPE)));
  if (type == nullptr) {
    return nullptr;
  }
  if (FAILED(copy_media_type(format, interval, *type))) {
    CoTaskMemFree(type);
    return nullptr;
  }
  return type;
}

std::optional<Requested>
validate_requested(const AM_MEDIA_TYPE &type) noexcept {
  if (type.majortype != MEDIATYPE_Video ||
      type.formattype != FORMAT_VideoInfo ||
      type.cbFormat < sizeof(VIDEOINFOHEADER) || type.pbFormat == nullptr) {
    return std::nullopt;
  }
  const auto &header =
      *reinterpret_cast<const VIDEOINFOHEADER *>(type.pbFormat);
  const BITMAPINFOHEADER &bitmap = header.bmiHeader;
  for (const FormatInfo &entry : kFormats) {
    if (type.subtype != entry.subtype) {
      continue;
    }
    const REFERENCE_TIME interval = header.AvgTimePerFrame;
    const bool interval_ok =
        interval == 0 || (interval >= kMinInterval && interval <= kMaxInterval);
    if (bitmap.biWidth != kWidth || bitmap.biHeight != kHeight ||
        bitmap.biCompression != entry.fourcc || !interval_ok) {
      return std::nullopt;
    }
    return Requested{entry.format, interval == 0 ? kDefaultInterval : interval};
  }
  return std::nullopt;
}

namespace {

// "Empty" as Microsoft's own code reads it: "If rcTarget is empty, use the
// whole image." then IsRectEmpty (Windows-classic-samples 434f6002,
// Samples/Win7Samples/multimedia/WMP/Wizards/wmpwiz/templates/1033/dspplugin/
// sample_video.cpp L2111-2112), whose rule ("no area": right <= left or
// bottom <= top) is written out here so the DLL imports nothing of user32
// for it. A sub-rectangle asks for bytes the stream does not write.
bool empty_or_whole(const RECT &rect) noexcept {
  const bool empty = rect.right <= rect.left || rect.bottom <= rect.top;
  return empty || (rect.left == 0 && rect.top == 0 && rect.right == kWidth &&
                   rect.bottom == kHeight);
}

} // namespace

bool describes_stream(const AM_MEDIA_TYPE &type, Format format,
                      REFERENCE_TIME interval) noexcept {
  const std::optional<Requested> requested = validate_requested(type);
  if (!requested || requested->format != format ||
      requested->interval != interval) {
    return false;
  }
  const auto &header =
      *reinterpret_cast<const VIDEOINFOHEADER *>(type.pbFormat);
  return empty_or_whole(header.rcSource) && empty_or_whole(header.rcTarget);
}

bool partial_type_admits(const AM_MEDIA_TYPE &partial, Format format) noexcept {
  const FormatInfo &entry = info(format);
  return (partial.majortype == GUID_NULL ||
          partial.majortype == MEDIATYPE_Video) &&
         (partial.subtype == GUID_NULL || partial.subtype == entry.subtype) &&
         (partial.formattype == GUID_NULL ||
          partial.formattype == FORMAT_VideoInfo);
}

// Adapted from libdshowcapture's OutputPin::GetStreamCaps, Copyright (C) 2023
// Lain Bailey, LGPL-2.1-or-later: see the notice at the top of this file.
// A change to this function adds a dated line under "Adapted for Garim on".
// Changed when adapted: MaxFrameInterval is 1 fps rather than the entry's own
// interval, so a consumer may ask for a lower rate, and the bit rates follow
// from it.
void fill_stream_caps(Format format, VIDEO_STREAM_CONFIG_CAPS &caps) noexcept {
  const FormatInfo &entry = info(format);
  caps = {};
  caps.guid = FORMAT_VideoInfo;
  caps.MinFrameInterval = kMinInterval;
  caps.MaxFrameInterval = kMaxInterval;
  caps.MinOutputSize.cx = kWidth;
  caps.MinOutputSize.cy = kHeight;
  caps.MaxOutputSize = caps.MinOutputSize;
  caps.InputSize = caps.MinOutputSize;
  caps.MinCroppingSize = caps.MinOutputSize;
  caps.MaxCroppingSize = caps.MinOutputSize;
  caps.CropGranularityX = kWidth;
  caps.CropGranularityY = kHeight;
  caps.MinBitsPerSecond =
      static_cast<LONG>(bits_per_second(entry, kMaxInterval));
  caps.MaxBitsPerSecond =
      static_cast<LONG>(bits_per_second(entry, kMinInterval));
}

} // namespace garim
