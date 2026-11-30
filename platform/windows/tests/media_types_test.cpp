// SPDX-License-Identifier: GPL-3.0-or-later
//
// The format table, IAMStreamConfig's capabilities, and what SetFormat
// accepts.

#include "check.h"
#include "com_util.h"
#include "filter.h"
#include "identity.h"
#include "media_types.h"

#include <uuids.h>

using namespace garim;

namespace {

// The pin of a new filter, through FindPin as a consumer would get it.
ComPtr<IAMStreamConfig> new_stream_config(ComPtr<IBaseFilter> &filter) {
  filter.Attach(Filter::create());
  ComPtr<IPin> pin;
  ComPtr<IAMStreamConfig> config;
  if (filter && SUCCEEDED(filter->FindPin(kPinName, &pin))) {
    pin.As(&config);
  }
  return config;
}

struct TypeWithHeader {
  AM_MEDIA_TYPE type{};
  VIDEOINFOHEADER header{};
  explicit TypeWithHeader(Format format,
                          REFERENCE_TIME interval = kDefaultInterval) {
    fill_media_type(format, interval, type, header);
  }
};

void media_types_table() {
  CHECK(kFormats[0].format == Format::I420);
  CHECK(kFormats[1].format == Format::YUY2);
  CHECK(kFormats[2].format == Format::NV12);
  const DWORD sizes[] = {1382400, 1843200, 1382400};
  const WORD bits[] = {12, 16, 12};
  for (size_t i = 0; i < kFormats.size(); ++i) {
    const FormatInfo &entry = kFormats[i];
    TypeWithHeader t(entry.format);
    CHECK(t.type.majortype == MEDIATYPE_Video);
    CHECK(t.type.subtype == entry.subtype);
    CHECK(t.type.subtype.Data1 == entry.fourcc);
    CHECK(t.type.formattype == FORMAT_VideoInfo);
    CHECK(t.type.bFixedSizeSamples == TRUE);
    CHECK(t.type.bTemporalCompression == FALSE);
    CHECK(t.type.lSampleSize == sizes[i]);
    CHECK(t.type.cbFormat == sizeof(VIDEOINFOHEADER));
    CHECK(t.type.pbFormat == reinterpret_cast<BYTE *>(&t.header));
    CHECK(t.type.pUnk == nullptr);
    const VIDEOINFOHEADER &h = t.header;
    CHECK(h.rcSource.left == 0 && h.rcSource.top == 0 &&
          h.rcSource.right == 1280 && h.rcSource.bottom == 720);
    CHECK(EqualRect(&h.rcSource, &h.rcTarget));
    CHECK(h.AvgTimePerFrame == 333333);
    CHECK(h.dwBitRate == sizes[i] * 8 * 30);
    CHECK(h.dwBitErrorRate == 0);
    CHECK(h.bmiHeader.biSize == 40);
    CHECK(h.bmiHeader.biWidth == 1280);
    CHECK(h.bmiHeader.biHeight == 720);
    CHECK(h.bmiHeader.biPlanes == 1);
    CHECK(h.bmiHeader.biBitCount == bits[i]);
    CHECK(h.bmiHeader.biSizeImage == sizes[i]);
    CHECK(h.bmiHeader.biCompression == entry.fourcc);
  }
  CHECK(kFormats[0].subtype.Data1 == 0x30323449); // "I420"
  CHECK(kFormats[1].subtype == MEDIASUBTYPE_YUY2);
  CHECK(kFormats[2].subtype == MEDIASUBTYPE_NV12);

  MediaTypePtr heap(new_media_type(Format::YUY2, 666666));
  CHECK(heap.get() != nullptr);
  if (heap.get() != nullptr) {
    CHECK(heap.get()->subtype == MEDIASUBTYPE_YUY2);
    CHECK(heap.get()->cbFormat == sizeof(VIDEOINFOHEADER));
    const auto *h = reinterpret_cast<VIDEOINFOHEADER *>(heap.get()->pbFormat);
    CHECK(h != nullptr && h->AvgTimePerFrame == 666666);
    CHECK(h != nullptr && h->dwBitRate == 1843200u * 8 * 15);
  }
}

void stream_caps() {
  ComPtr<IBaseFilter> filter;
  ComPtr<IAMStreamConfig> config = new_stream_config(filter);
  CHECK(config);
  if (!config) {
    return;
  }
  int count = 0;
  int size = 0;
  CHECK(config->GetNumberOfCapabilities(&count, &size) == S_OK);
  CHECK(count == 3);
  CHECK(size == sizeof(VIDEO_STREAM_CONFIG_CAPS));
  CHECK(config->GetNumberOfCapabilities(nullptr, &size) == E_POINTER);
  CHECK(config->GetNumberOfCapabilities(&count, nullptr) == E_POINTER);

  for (int i = 0; i < 3; ++i) {
    MediaTypePtr type;
    VIDEO_STREAM_CONFIG_CAPS caps{};
    CHECK(config->GetStreamCaps(i, type.put(),
                                reinterpret_cast<BYTE *>(&caps)) == S_OK);
    CHECK(type.get() != nullptr &&
          type.get()->subtype == kFormats[static_cast<size_t>(i)].subtype);
    CHECK(type.get() != nullptr && validate_requested(*type.get()));
    CHECK(caps.guid == FORMAT_VideoInfo);
    CHECK(caps.MinFrameInterval == 333333);
    CHECK(caps.MaxFrameInterval == 10000000);
    CHECK(caps.MinOutputSize.cx == 1280 && caps.MinOutputSize.cy == 720);
    CHECK(caps.MaxOutputSize.cx == 1280 && caps.MaxOutputSize.cy == 720);
    CHECK(caps.InputSize.cx == 1280 && caps.InputSize.cy == 720);
    CHECK(caps.CropGranularityX == 1280 && caps.CropGranularityY == 720);
    CHECK(caps.MinBitsPerSecond > 0 &&
          caps.MinBitsPerSecond <= caps.MaxBitsPerSecond);
  }
  MediaTypePtr type;
  VIDEO_STREAM_CONFIG_CAPS caps{};
  BYTE *raw = reinterpret_cast<BYTE *>(&caps);
  CHECK(config->GetStreamCaps(3, type.put(), raw) == S_FALSE);
  CHECK(type.get() == nullptr);
  CHECK(config->GetStreamCaps(-1, type.put(), raw) == E_INVALIDARG);
  CHECK(config->GetStreamCaps(0, nullptr, raw) == E_POINTER);
  CHECK(config->GetStreamCaps(0, type.put(), nullptr) == E_POINTER);
}

void set_format_rules() {
  ComPtr<IBaseFilter> filter;
  ComPtr<IAMStreamConfig> config = new_stream_config(filter);
  CHECK(config);
  if (!config) {
    return;
  }
  for (const FormatInfo &entry : kFormats) {
    TypeWithHeader t(entry.format);
    CHECK(config->SetFormat(&t.type) == S_OK);
    MediaTypePtr current;
    CHECK(config->GetFormat(current.put()) == S_OK);
    CHECK(current.get() != nullptr && current.get()->subtype == entry.subtype);
  }
  {
    TypeWithHeader t(Format::I420, 0);
    CHECK(config->SetFormat(&t.type) == S_OK);
    MediaTypePtr current;
    CHECK(config->GetFormat(current.put()) == S_OK);
    const auto *h =
        current.get() == nullptr
            ? nullptr
            : reinterpret_cast<VIDEOINFOHEADER *>(current.get()->pbFormat);
    CHECK(h != nullptr && h->AvgTimePerFrame == 333333);
  }
  {
    TypeWithHeader t(Format::I420, 666666);
    CHECK(config->SetFormat(&t.type) == S_OK);
    MediaTypePtr current;
    CHECK(config->GetFormat(current.put()) == S_OK);
    const auto *h =
        current.get() == nullptr
            ? nullptr
            : reinterpret_cast<VIDEOINFOHEADER *>(current.get()->pbFormat);
    CHECK(h != nullptr && h->AvgTimePerFrame == 666666);
  }

  auto rejected = [&](void (*spoil)(TypeWithHeader &)) {
    TypeWithHeader t(Format::YUY2);
    spoil(t);
    return config->SetFormat(&t.type) == VFW_E_INVALIDMEDIATYPE;
  };
  CHECK(rejected([](TypeWithHeader &t) {
    t.header.bmiHeader.biWidth = 640;
    t.header.bmiHeader.biHeight = 480;
  }));
  CHECK(rejected([](TypeWithHeader &t) {
    t.type.subtype = MEDIASUBTYPE_RGB32;
    t.header.bmiHeader.biCompression = BI_RGB;
  }));
  CHECK(rejected(
      [](TypeWithHeader &t) { t.type.formattype = FORMAT_VideoInfo2; }));
  CHECK(rejected([](TypeWithHeader &t) { t.type.pbFormat = nullptr; }));
  CHECK(rejected([](TypeWithHeader &t) {
    t.type.cbFormat = sizeof(VIDEOINFOHEADER) - 1;
  }));
  CHECK(rejected([](TypeWithHeader &t) {
    t.header.bmiHeader.biCompression = fourcc('I', '4', '2', '0');
  }));
  CHECK(rejected([](TypeWithHeader &t) { t.header.AvgTimePerFrame = 100000; }));
  CHECK(
      rejected([](TypeWithHeader &t) { t.header.AvgTimePerFrame = 10000001; }));
  CHECK(
      rejected([](TypeWithHeader &t) { t.header.bmiHeader.biHeight = -720; }));
  CHECK(
      rejected([](TypeWithHeader &t) { t.type.majortype = MEDIATYPE_Audio; }));
  CHECK(config->SetFormat(nullptr) == E_POINTER);

  // A rejected type leaves the current one unchanged (I420 at 15 fps).
  MediaTypePtr current;
  CHECK(config->GetFormat(current.put()) == S_OK);
  CHECK(current.get() != nullptr &&
        current.get()->subtype == kFormats[0].subtype);

  // Not stopped: refused even for a valid type. Run on an unconnected pin
  // starts no thread, so no time passes in this test.
  CHECK(filter->Run(0) == S_OK);
  TypeWithHeader t(Format::NV12);
  CHECK(config->SetFormat(&t.type) == VFW_E_NOT_STOPPED);
  CHECK(filter->Pause() == S_OK);
  CHECK(config->SetFormat(&t.type) == VFW_E_NOT_STOPPED);
  CHECK(filter->Stop() == S_OK);
  CHECK(config->SetFormat(&t.type) == S_OK);
}

} // namespace

int main() {
  RUN(media_types_table);
  RUN(stream_caps);
  RUN(set_format_rules);
  return TEST_EXIT_CODE();
}
