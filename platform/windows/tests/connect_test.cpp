// SPDX-License-Identifier: GPL-3.0-or-later
//
// IPin::Connect against the probe's sink: the order types are tried in,
// partial and full requested types, a refused type, the allocator fallback,
// and the connection rules. Nothing streams: no time passes.

#include "check.h"
#include "com_util.h"
#include "filter.h"
#include "identity.h"
#include "media_types.h"
#include "sink.h"

#include <uuids.h>

using namespace garim;
using garim::probe::Sink;
using garim::probe::SinkOptions;

namespace {

struct Pair {
  ComPtr<IBaseFilter> filter;
  ComPtr<IPin> out;
  ComPtr<Sink> sink;
};

Pair new_pair(const SinkOptions &options = {}) {
  Pair p;
  p.filter.Attach(Filter::create());
  p.sink.Attach(Sink::create(options));
  CHECK(p.filter && p.sink);
  if (p.filter) {
    CHECK(p.filter->FindPin(kPinName, &p.out) == S_OK);
  }
  return p;
}

Format connected(Pair &p) {
  Format format = Format::I420;
  CHECK(p.sink->connected_format(format));
  AM_MEDIA_TYPE type{};
  CHECK(p.out->ConnectionMediaType(&type) == S_OK);
  CHECK(type.subtype == info(format).subtype);
  CHECK(type.cbFormat == sizeof(VIDEOINFOHEADER) && type.pbFormat != nullptr);
  free_media_type_contents(type);
  ComPtr<IPin> peer;
  CHECK(p.out->ConnectedTo(&peer) == S_OK && peer.Get() == p.sink->input());
  return format;
}

void disconnect(Pair &p) {
  CHECK(p.out->Disconnect() == S_OK);
  CHECK(p.out->Disconnect() == S_FALSE);
  CHECK(p.sink->input()->Disconnect() == S_OK);
}

void connect_without_type_takes_the_current_format_first() {
  Pair p = new_pair();
  CHECK(p.out->Connect(p.sink->input(), nullptr) == S_OK);
  CHECK(connected(p) == Format::I420);
  disconnect(p);

  ComPtr<IAMStreamConfig> config;
  CHECK(p.out.As(&config) == S_OK);
  AM_MEDIA_TYPE type{};
  VIDEOINFOHEADER header{};
  fill_media_type(Format::NV12, kDefaultInterval, type, header);
  CHECK(config->SetFormat(&type) == S_OK);
  CHECK(p.out->Connect(p.sink->input(), nullptr) == S_OK);
  CHECK(connected(p) == Format::NV12);
  disconnect(p);
}

void connect_without_type_walks_the_table() {
  SinkOptions options;
  options.accept_only = Format::YUY2;
  Pair p = new_pair(options);
  CHECK(p.out->Connect(p.sink->input(), nullptr) == S_OK);
  CHECK(connected(p) == Format::YUY2);
  disconnect(p);
}

void connect_with_partial_type() {
  Pair p = new_pair();
  AM_MEDIA_TYPE partial{};
  partial.majortype = MEDIATYPE_Video;
  partial.subtype = kFormats[2].subtype; // NV12, format type GUID_NULL
  CHECK(p.out->Connect(p.sink->input(), &partial) == S_OK);
  CHECK(connected(p) == Format::NV12);
  disconnect(p);

  partial.subtype = MEDIASUBTYPE_RGB24;
  CHECK(p.out->Connect(p.sink->input(), &partial) == VFW_E_NO_ACCEPTABLE_TYPES);
  ComPtr<IPin> peer;
  CHECK(p.out->ConnectedTo(&peer) == VFW_E_NOT_CONNECTED);
}

void connect_with_full_type() {
  Pair p = new_pair();
  AM_MEDIA_TYPE type{};
  VIDEOINFOHEADER header{};
  fill_media_type(Format::YUY2, 666666, type, header);
  CHECK(p.out->Connect(p.sink->input(), &type) == S_OK);
  CHECK(connected(p) == Format::YUY2);
  MediaTypePtr current;
  ComPtr<IAMStreamConfig> config;
  CHECK(p.out.As(&config) == S_OK);
  CHECK(config->GetFormat(current.put()) == S_OK);
  const auto *h = reinterpret_cast<VIDEOINFOHEADER *>(current.get()->pbFormat);
  CHECK(h->AvgTimePerFrame == 666666);

  // SetFormat on a connected pin: the same type is fine, another refused.
  CHECK(config->SetFormat(current.get()) == S_OK);
  fill_media_type(Format::I420, kDefaultInterval, type, header);
  CHECK(config->SetFormat(&type) == VFW_E_ALREADY_CONNECTED);
  disconnect(p);

  header.bmiHeader.biWidth = 640; // a full type the filter cannot make
  CHECK(p.out->Connect(p.sink->input(), &type) == VFW_E_TYPE_NOT_ACCEPTED);
}

void connect_refused_by_the_sink() {
  SinkOptions options;
  options.accept_only = Format::NV12;
  Pair p = new_pair(options);
  AM_MEDIA_TYPE type{};
  VIDEOINFOHEADER header{};
  fill_media_type(Format::I420, kDefaultInterval, type, header);
  CHECK(FAILED(p.out->Connect(p.sink->input(), &type)));
  ComPtr<IPin> peer;
  CHECK(p.out->ConnectedTo(&peer) == VFW_E_NOT_CONNECTED);
  CHECK(p.sink->input()->ConnectedTo(&peer) == VFW_E_NOT_CONNECTED);
}

void connect_falls_back_to_own_allocator() {
  SinkOptions options;
  options.refuse_allocator = true;
  Pair p = new_pair(options);
  CHECK(p.out->Connect(p.sink->input(), nullptr) == S_OK);
  CHECK(connected(p) == Format::I420);
  disconnect(p);
}

// The sink's allocator grants one byte less than the picture: the filter
// must not connect, since it would later write past the sample.
void connect_refuses_short_allocator() {
  SinkOptions options;
  options.allocator_fault = garim::probe::AllocatorFault::ShortProperties;
  Pair p = new_pair(options);
  CHECK(FAILED(p.out->Connect(p.sink->input(), nullptr)));
  ComPtr<IPin> peer;
  CHECK(p.out->ConnectedTo(&peer) == VFW_E_NOT_CONNECTED);
  CHECK(p.sink->input()->ConnectedTo(&peer) == VFW_E_NOT_CONNECTED);
}

void connection_rules() {
  Pair p = new_pair();
  CHECK(p.out->Connect(nullptr, nullptr) == E_POINTER);
  CHECK(p.out->Connect(p.sink->input(), nullptr) == S_OK);
  ComPtr<Sink> second;
  second.Attach(Sink::create({}));
  CHECK(p.out->Connect(second->input(), nullptr) == VFW_E_ALREADY_CONNECTED);
  // Pause commits the allocator; while not stopped nothing reconnects.
  CHECK(p.filter->Pause() == S_OK);
  CHECK(p.out->Disconnect() == VFW_E_NOT_STOPPED);
  CHECK(p.filter->Stop() == S_OK);
  disconnect(p);
  CHECK(p.filter->Pause() == S_OK);
  CHECK(p.out->Connect(second->input(), nullptr) == VFW_E_NOT_STOPPED);
  CHECK(p.filter->Stop() == S_OK);
  CHECK(p.out->ReceiveConnection(second->input(), nullptr) == E_UNEXPECTED);
  CHECK(p.out->EndOfStream() == E_UNEXPECTED);
  CHECK(p.out->BeginFlush() == E_UNEXPECTED);
  CHECK(p.out->EndFlush() == E_UNEXPECTED);
  CHECK(p.out->NewSegment(0, 0, 1.0) == E_UNEXPECTED);
  AM_MEDIA_TYPE type{};
  VIDEOINFOHEADER header{};
  fill_media_type(Format::NV12, kDefaultInterval, type, header);
  CHECK(p.out->QueryAccept(&type) == S_OK);
  header.bmiHeader.biHeight = 480;
  CHECK(p.out->QueryAccept(&type) == S_FALSE);
}

} // namespace

int main() {
  CoInit com(COINIT_MULTITHREADED);
  RUN(connect_without_type_takes_the_current_format_first);
  RUN(connect_without_type_walks_the_table);
  RUN(connect_with_partial_type);
  RUN(connect_with_full_type);
  RUN(connect_refused_by_the_sink);
  RUN(connect_falls_back_to_own_allocator);
  RUN(connect_refuses_short_allocator);
  RUN(connection_rules);
  CHECK(DllCanUnloadNow() == S_OK);
  return TEST_EXIT_CODE();
}
