// SPDX-License-Identifier: GPL-3.0-or-later
//
// IPin::Connect against the probe's sink: the order types are tried in,
// partial and full requested types, a refused type, the allocator fallback,
// and the connection rules; and what IPin::QueryAccept admits in each state
// (README.md, "Behaviour"). One test streams, the one on a stop from inside
// Receive, and waits for the thread it leaves unjoined to go; every other
// test calls Run only on an unconnected filter, which starts no thread.

#include "check.h"
#include "com_util.h"
#include "filter.h"
#include "identity.h"
#include "media_types.h"
#include "sink.h"

#include <uuids.h>

#include <atomic>
#include <cstdio>

using namespace garim;
using garim::probe::AskingOptions;
using garim::probe::AskingReport;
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

// QueryAccept for `format` at `interval`; an interval of 0 is asked as 0.
HRESULT accept(IPin *out, Format format, REFERENCE_TIME interval) {
  AM_MEDIA_TYPE type{};
  VIDEOINFOHEADER header{};
  fill_media_type(format, interval, type, header);
  header.AvgTimePerFrame = interval;
  return out->QueryAccept(&type);
}

// Every format at the default and at a lower rate.
bool admits_all(IPin *out) {
  bool all = true;
  for (const FormatInfo &entry : kFormats) {
    all = all && accept(out, entry.format, kDefaultInterval) == S_OK &&
          accept(out, entry.format, 666666) == S_OK;
  }
  return all;
}

// `format` at `interval`, and no other format at it.
bool admits_only(IPin *out, Format format,
                 REFERENCE_TIME interval = kDefaultInterval) {
  bool only = accept(out, format, interval) == S_OK;
  for (const FormatInfo &entry : kFormats) {
    if (entry.format != format) {
      only = only && accept(out, entry.format, interval) == S_FALSE;
    }
  }
  return only;
}

void connect_as(Pair &p, Format format,
                REFERENCE_TIME interval = kDefaultInterval) {
  AM_MEDIA_TYPE type{};
  VIDEOINFOHEADER header{};
  fill_media_type(format, interval, type, header);
  CHECK(p.out->Connect(p.sink->input(), &type) == S_OK);
}

// A pair whose sink asks the camera's pin as `asking` says. The pin is
// held raw: call disarm_and_disconnect before the pair goes.
Pair new_asking_pair(AskingOptions asking) {
  Pair p;
  p.filter.Attach(Filter::create());
  CHECK(p.filter && p.filter->FindPin(kPinName, &p.out) == S_OK);
  asking.pin = p.out.Get();
  SinkOptions options;
  options.asking = asking;
  p.sink.Attach(Sink::create(options));
  CHECK(p.sink);
  return p;
}

void disarm_and_disconnect(Pair &p) {
  p.sink->disarm_asking();
  p.out->Disconnect();
  p.sink->input()->Disconnect();
}

void query_accept_unconnected_stopped_admits_the_three_formats() {
  Pair p = new_pair();
  CHECK(admits_all(p.out.Get()));
  CHECK(p.out->QueryAccept(nullptr) == E_POINTER);
}

void query_accept_connected_stopped_admits_another_format() {
  Pair p = new_pair();
  connect_as(p, Format::NV12);
  CHECK(admits_all(p.out.Get()));
  disconnect(p);
}

void query_accept_paused_admits_only_the_streams_type() {
  Pair p = new_pair();
  connect_as(p, Format::NV12);
  CHECK(p.filter->Pause() == S_OK);
  CHECK(admits_only(p.out.Get(), Format::NV12));
  CHECK(accept(p.out.Get(), Format::NV12, 0) == S_OK);
  CHECK(accept(p.out.Get(), Format::NV12, 666666) == S_FALSE);
  // The pin's own connection type describes the stream.
  AM_MEDIA_TYPE type{};
  CHECK(p.out->ConnectionMediaType(&type) == S_OK);
  CHECK(p.out->QueryAccept(&type) == S_OK);
  free_media_type_contents(type);
  CHECK(p.out->QueryAccept(nullptr) == E_POINTER);
  CHECK(p.filter->Stop() == S_OK);
  disconnect(p);
}

void query_accept_connected_at_a_non_default_interval_refuses_zero() {
  Pair p = new_pair();
  connect_as(p, Format::YUY2, 666666);
  CHECK(p.filter->Pause() == S_OK);
  CHECK(admits_only(p.out.Get(), Format::YUY2, 666666));
  CHECK(accept(p.out.Get(), Format::YUY2, 0) == S_FALSE);
  CHECK(accept(p.out.Get(), Format::YUY2, kDefaultInterval) == S_FALSE);
  CHECK(p.filter->Stop() == S_OK);
  disconnect(p);
}

// The allocator's Commit runs while the filter's state changes; an answer
// there must come (no lock that Pause holds; a hang ends at CTest's
// TIMEOUT) and be the strict one.
void query_accept_inside_commit_admits_only_the_streams_type() {
  AskingOptions asking;
  asking.on_commit = true;
  Pair p = new_asking_pair(asking);
  connect_as(p, Format::NV12);
  CHECK(p.filter->Pause() == S_OK);
  const AskingReport r = p.sink->asking_report();
  CHECK(r.commit_calls == 1);
  CHECK(r.commits[0].own == S_OK);
  CHECK(r.commits[0].other == S_FALSE);
  CHECK(p.filter->Stop() == S_OK);
  disarm_and_disconnect(p);
}

// Stop decommits before it counts the stream as ended: a renderer asking
// inside Decommit gets the strict answer.
void query_accept_inside_decommit_admits_only_the_streams_type() {
  AskingOptions asking;
  asking.on_decommit = true;
  Pair p = new_asking_pair(asking);
  connect_as(p, Format::YUY2);
  CHECK(p.filter->Pause() == S_OK);
  CHECK(p.filter->Stop() == S_OK);
  const AskingReport r = p.sink->asking_report();
  CHECK(r.decommit_calls >= 1);
  CHECK(r.decommits[0].own == S_OK);
  CHECK(r.decommits[0].other == S_FALSE);
  disarm_and_disconnect(p);
}

void query_accept_strict_after_unconnected_pause_and_stop() {
  Pair p = new_pair();
  CHECK(p.filter->Pause() == S_OK);
  CHECK(p.filter->Stop() == S_OK);
  connect_as(p, Format::I420);
  CHECK(p.filter->Pause() == S_OK);
  CHECK(admits_only(p.out.Get(), Format::I420));
  CHECK(p.filter->Stop() == S_OK);
  disconnect(p);
}

// Strict exactly while not stopped, however the steps repeat; a Commit that
// fails leaves the filter stopped and the pin lenient.
void query_accept_pairs_commitments_with_stops() {
  Pair p = new_pair();
  connect_as(p, Format::I420);
  CHECK(p.filter->Pause() == S_OK);
  CHECK(admits_only(p.out.Get(), Format::I420));
  CHECK(p.filter->Pause() == S_OK);
  CHECK(admits_only(p.out.Get(), Format::I420));
  CHECK(p.filter->Stop() == S_OK);
  CHECK(admits_all(p.out.Get()));
  CHECK(p.filter->Stop() == S_OK);
  CHECK(admits_all(p.out.Get()));
  disconnect(p);
  CHECK(p.filter->Run(0) == S_OK);
  CHECK(admits_only(p.out.Get(), Format::I420));
  CHECK(p.filter->Pause() == S_OK);
  CHECK(admits_only(p.out.Get(), Format::I420));
  CHECK(p.filter->Stop() == S_OK);
  CHECK(admits_all(p.out.Get()));
  CHECK(p.filter->Run(0) == S_OK);
  CHECK(admits_only(p.out.Get(), Format::I420));
  CHECK(p.filter->Stop() == S_OK);
  CHECK(admits_all(p.out.Get()));

  AskingOptions failing;
  failing.fail_commit = true;
  Pair f = new_asking_pair(failing);
  connect_as(f, Format::I420);
  CHECK(FAILED(f.filter->Pause()));
  FILTER_STATE state = State_Running;
  CHECK(f.filter->GetState(0, &state) == S_OK && state == State_Stopped);
  CHECK(admits_all(f.out.Get()));
  CHECK(f.filter->Stop() == S_OK);
  CHECK(admits_all(f.out.Get()));
  disarm_and_disconnect(f);
}

// SetFormat on an unconnected pin sets the type a later Pause is strict to.
void query_accept_follows_set_format_while_unconnected() {
  Pair p = new_pair();
  ComPtr<IAMStreamConfig> config;
  CHECK(p.out.As(&config) == S_OK);
  AM_MEDIA_TYPE type{};
  VIDEOINFOHEADER header{};
  fill_media_type(Format::YUY2, 666666, type, header);
  CHECK(config->SetFormat(&type) == S_OK);
  CHECK(p.filter->Pause() == S_OK);
  CHECK(admits_only(p.out.Get(), Format::YUY2, 666666));
  CHECK(accept(p.out.Get(), Format::YUY2, kDefaultInterval) == S_FALSE);
  CHECK(p.filter->Stop() == S_OK);
}

// What a pass-through filter does after an S_OK while stopped: reconnect
// the pin with that type.
void a_stopped_reconnection_to_another_format_after_asking_succeeds() {
  Pair p = new_pair();
  connect_as(p, Format::NV12);
  CHECK(accept(p.out.Get(), Format::YUY2, kDefaultInterval) == S_OK);
  disconnect(p);
  connect_as(p, Format::YUY2);
  CHECK(connected(p) == Format::YUY2);
  disconnect(p);
}

// What the allocator's Decommit saw on its first call. Static: the filter's
// last Decommit may come from its destructor on the detached streaming
// thread, after the test's own frame is gone.
struct LockAsk {
  Filter *filter = nullptr;
  UniqueHandle asked; // manual reset
  std::atomic<int> calls{0};
  std::atomic<bool> was_free{false};
  std::atomic<DWORD> thread{0};
};

void ask_whether_the_lock_is_free(void *context) {
  auto *ask = static_cast<LockAsk *>(context);
  if (ask->calls.fetch_add(1) != 0) {
    return;
  }
  ask->was_free = ask->filter->lock_is_free_for_test();
  ask->thread = GetCurrentThreadId();
  SetEvent(ask->asked.get());
}

// For a streaming test that failed half-way: lets a Receive parked in the
// sink's hold go (the release event is auto-reset, so a hold not reached yet
// returns at once), stops the filter, which may still run or be paused, and
// disconnects, so the filter's destructor has no thread to wait for.
void give_up_streaming(Pair &p) {
  p.sink->release_hold();
  p.filter->Stop();
  disarm_and_disconnect(p);
}

// A Stop made by the sink from inside Receive decommits while the stopping
// thread still holds the filter's lock, so a Run from another thread cannot
// slip in between and have its stream decommitted (issue #229). The streaming
// thread here runs from the test executable and leaves through that module's
// handle. Null readers and wake names: no table is opened and no host is
// started, and the first tick's "not running" placeholder reaches Receive.
void a_stop_from_receive_decommits_while_holding_the_filters_lock() {
  wchar_t frames[64];
  swprintf_s(frames, L"Local\\garim-connect-test-%lu", GetCurrentProcessId());
  Filter *filter = Filter::create(frames, nullptr, nullptr);
  static LockAsk ask;
  ask.filter = filter;
  ask.asked.reset(CreateEventW(nullptr, TRUE, FALSE, nullptr));
  Pair p;
  p.filter.Attach(filter);
  CHECK(p.filter && ask.asked);
  if (!p.filter || !ask.asked) {
    return;
  }
  CHECK(p.filter->FindPin(kPinName, &p.out) == S_OK);
  SinkOptions options;
  options.stop_in_receive = p.filter.Get();
  options.asking.pin = p.out.Get();
  options.asking.in_decommit = ask_whether_the_lock_is_free;
  options.asking.in_decommit_context = &ask;
  p.sink.Attach(Sink::create(options));
  CHECK(p.sink);
  connect_as(p, Format::I420);
  p.sink->hold_next_receive();

  const HRESULT run = p.filter->Run(0);
  CHECK(run == S_OK);
  if (run != S_OK) {
    give_up_streaming(p);
    return;
  }
  // No filter method is called until the hook has answered: even a shared
  // hold of the lock here would make its try fail on any code.
  DWORD wait = WaitForSingleObject(ask.asked.get(), 5000);
  CHECK(wait == WAIT_OBJECT_0);
  if (wait != WAIT_OBJECT_0) {
    give_up_streaming(p);
    return;
  }
  CHECK(!ask.was_free);
  CHECK(ask.thread != GetCurrentThreadId());

  // Signalled after Stop has returned inside Receive, when the streaming
  // thread holds its own reference to the filter.
  wait = WaitForSingleObject(p.sink->held_event(), 5000);
  CHECK(wait == WAIT_OBJECT_0);
  if (wait != WAIT_OBJECT_0) {
    give_up_streaming(p);
    return;
  }
  HRESULT stopped = E_FAIL;
  CHECK(p.sink->stopped_in_receive(stopped) && stopped == S_OK);
  // Before the releases, while the thread is held: Disconnect lets the
  // filter's allocator go, so no later Decommit of the destructor reaches
  // the sink's allocator after the test.
  disarm_and_disconnect(p);
  p.sink->release_hold();
  p.sink.Reset(); // first: it points at the camera
  p.out.Reset();
  p.filter.Reset();

  // The thread stopped from inside Receive drops its reference to the filter
  // and to the module only as it leaves; polled as the probe's
  // stop-in-receive pass does (probe/main.cpp), since a module cannot signal
  // its own last release.
  HRESULT unload = S_FALSE;
  for (int waited_ms = 0; waited_ms <= 5000; waited_ms += 50) {
    unload = DllCanUnloadNow();
    if (unload == S_OK) {
      break;
    }
    Sleep(50);
  }
  CHECK(unload == S_OK);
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
  RUN(query_accept_unconnected_stopped_admits_the_three_formats);
  RUN(query_accept_connected_stopped_admits_another_format);
  RUN(query_accept_paused_admits_only_the_streams_type);
  RUN(query_accept_connected_at_a_non_default_interval_refuses_zero);
  RUN(query_accept_inside_commit_admits_only_the_streams_type);
  RUN(query_accept_inside_decommit_admits_only_the_streams_type);
  RUN(query_accept_strict_after_unconnected_pause_and_stop);
  RUN(query_accept_pairs_commitments_with_stops);
  RUN(query_accept_follows_set_format_while_unconnected);
  RUN(a_stopped_reconnection_to_another_format_after_asking_succeeds);
  RUN(a_stop_from_receive_decommits_while_holding_the_filters_lock);
  CHECK(DllCanUnloadNow() == S_OK);
  return TEST_EXIT_CODE();
}
