// SPDX-License-Identifier: GPL-3.0-or-later
//
// The filter streaming from a host section into the probe's sink, in this
// process, under a test name: Pause and Stop let go of the section even
// while the streaming thread is blocked in the sink's Receive, a stream
// that ends lets go, Run after Pause reads again, and a sample that carries
// a new media type is filled in the negotiated format. These run in real
// time (the filter ticks on its own clock); each wait is bounded.

#include "check.h"
#include "filter.h"
#include "identity.h"
#include "sink.h"
#include "test_section.h"

#include <atomic>
#include <cstdio>
#include <string>

using namespace garim;
using garim::probe::Sink;
using garim::probe::SinkOptions;

namespace {

// A host that publishes a fresh frame every 10 ms on its own thread.
class TestHost {
public:
  explicit TestHost(const std::wstring &name)
      : section_(name, test::host_sddl()) {
    if (section_.ok) {
      test::write_header(section_.view, GARIM_HOST_RUNNING);
      thread_.reset(CreateThread(nullptr, 0, run, this, 0, nullptr));
    }
  }
  TestHost(const TestHost &) = delete;
  TestHost &operator=(const TestHost &) = delete;
  ~TestHost() { stop(); }
  bool ok() const { return section_.ok && thread_; }
  // Stops writing and closes the section's handle, as a killed host.
  void stop() {
    stop_ = true;
    if (thread_) {
      WaitForSingleObject(thread_.get(), INFINITE);
      thread_.reset();
    }
    section_.close();
  }

private:
  static DWORD WINAPI run(void *self) {
    auto *host = static_cast<TestHost *>(self);
    uint32_t published = 0;
    uint16_t index = 0;
    while (!host->stop_) {
      published = test::write_frame(host->section_.view, published, test::qpc(),
                                    index++);
      Sleep(10);
    }
    return 0;
  }

  test::NamedSection section_;
  UniqueHandle thread_;
  std::atomic<bool> stop_{false};
};

struct Pair {
  ComPtr<Filter> filter;
  ComPtr<IPin> out;
  ComPtr<Sink> sink;
};

Pair connected(const std::wstring &name, const SinkOptions &options = {}) {
  Pair p;
  p.filter.Attach(Filter::create(name.c_str()));
  p.sink.Attach(Sink::create(options));
  CHECK(p.filter && p.sink);
  if (p.filter && p.sink) {
    CHECK(p.filter->FindPin(kPinName, &p.out) == S_OK);
    CHECK(p.out->Connect(p.sink->input(), nullptr) == S_OK);
    CHECK(p.sink->Run(0) == S_OK);
  }
  return p;
}

void disconnect(Pair &p) {
  p.filter->Stop();
  p.out->Disconnect();
  p.sink->input()->Disconnect();
}

bool wait_for(bool (*done)(void *), void *context, DWORD ms) {
  const ULONGLONG end = GetTickCount64() + ms;
  while (!done(context)) {
    if (GetTickCount64() >= end) {
      return false;
    }
    Sleep(10);
  }
  return true;
}

struct Want {
  Sink *sink;
  uint64_t count;
};

bool host_frames_reach(Sink *sink, uint64_t count) {
  Want want{sink, count};
  return wait_for(
      [](void *w) {
        auto *want = static_cast<Want *>(w);
        return want->sink->stats().host_frames >= want->count;
      },
      &want, 3000);
}

bool frames_reach(Sink *sink, uint64_t count) {
  Want want{sink, count};
  return wait_for(
      [](void *w) {
        auto *want = static_cast<Want *>(w);
        return want->sink->stats().frames >= want->count;
      },
      &want, 3000);
}

bool name_frees(const std::wstring &name) {
  return wait_for(
      [](void *n) {
        return test::name_is_free(*static_cast<std::wstring *>(n));
      },
      const_cast<std::wstring *>(&name), 2000);
}

// Run from Stopped suspends on the way (pause_locked) and must resume after
// it, or the first run would read nothing.
void the_first_run_from_stopped_reads() {
  const std::wstring name = test::test_name(L"first-run");
  TestHost host(name);
  CHECK(host.ok());
  Pair p = connected(name);
  CHECK(p.filter->Run(0) == S_OK);
  CHECK(host_frames_reach(p.sink.Get(), 3));
  CHECK(p.sink->stats().picture_bad == 0);
  disconnect(p);
}

// The thread is held inside the sink's Receive; `pause` returns and the
// host, gone, must leave the name free: the filter holds nothing.
void pause_lets_go_of_the_section_while_the_thread_is_blocked_downstream() {
  const std::wstring name = test::test_name(L"pause-blocked");
  TestHost host(name);
  Pair p = connected(name);
  CHECK(p.filter->Run(0) == S_OK);
  CHECK(host_frames_reach(p.sink.Get(), 3));
  p.sink->hold_next_receive();
  CHECK(WaitForSingleObject(p.sink->held_event(), 2000) == WAIT_OBJECT_0);
  CHECK(p.filter->Pause() == S_OK);
  host.stop();
  CHECK(name_frees(name));
  p.sink->release_hold();
  disconnect(p);
}

DWORD WINAPI stop_filter(void *filter) {
  static_cast<Filter *>(filter)->Stop();
  return 0;
}

// Stop joins the thread, which is held in Receive: called on another
// thread, it lets go of the section before it waits.
void stop_lets_go_of_the_section_while_the_thread_is_blocked_downstream() {
  const std::wstring name = test::test_name(L"stop-blocked");
  TestHost host(name);
  Pair p = connected(name);
  CHECK(p.filter->Run(0) == S_OK);
  CHECK(host_frames_reach(p.sink.Get(), 3));
  p.sink->hold_next_receive();
  CHECK(WaitForSingleObject(p.sink->held_event(), 2000) == WAIT_OBJECT_0);
  UniqueHandle stopping(
      CreateThread(nullptr, 0, stop_filter, p.filter.Get(), 0, nullptr));
  host.stop();
  CHECK(name_frees(name));
  p.sink->release_hold();
  CHECK(WaitForSingleObject(stopping.get(), 5000) == WAIT_OBJECT_0);
  disconnect(p);
}

// Paused from Stopped, then Run: a host that started meanwhile is read.
void run_after_pause_reads_again() {
  const std::wstring name = test::test_name(L"pause-run");
  Pair p = connected(name);
  {
    TestHost host(name);
    CHECK(p.filter->Run(0) == S_OK);
    CHECK(host_frames_reach(p.sink.Get(), 3));
    CHECK(p.filter->Pause() == S_OK);
    host.stop();
    CHECK(name_frees(name));
  }
  CHECK(p.filter->Stop() == S_OK);
  CHECK(p.filter->Pause() == S_OK); // Stopped -> Paused holds nothing either
  TestHost again(name);
  CHECK(again.ok());
  p.sink->reset_stats();
  CHECK(p.filter->Run(0) == S_OK);
  CHECK(host_frames_reach(p.sink.Get(), 3));
  disconnect(p);
}

// Receive fails at the fifth sample: the stream ends with the filter still
// running, and the section is let go.
void a_stream_that_ends_by_itself_lets_go_of_the_section() {
  const std::wstring name = test::test_name(L"ends");
  TestHost host(name);
  SinkOptions options;
  options.fail_at = 5;
  Pair p = connected(name, options);
  CHECK(p.filter->Run(0) == S_OK);
  CHECK(frames_reach(p.sink.Get(), 5));
  host.stop();
  CHECK(name_frees(name));
  disconnect(p);
}

void a_sample_with_a_new_media_type_is_filled_in_the_negotiated_format() {
  const std::wstring name = test::test_name(L"typed");
  TestHost host(name);
  SinkOptions options;
  options.attach_media_type = true;
  Pair p = connected(name, options);
  Format format = Format::YUY2;
  CHECK(p.sink->connected_format(format) && format == Format::I420);
  CHECK(p.filter->Run(0) == S_OK);
  CHECK(host_frames_reach(p.sink.Get(), 3));
  CHECK(p.sink->stats().picture_bad == 0);
  disconnect(p);
}

} // namespace

int main() {
  CoInit com(COINIT_MULTITHREADED);
  RUN(the_first_run_from_stopped_reads);
  RUN(pause_lets_go_of_the_section_while_the_thread_is_blocked_downstream);
  RUN(stop_lets_go_of_the_section_while_the_thread_is_blocked_downstream);
  RUN(run_after_pause_reads_again);
  RUN(a_stream_that_ends_by_itself_lets_go_of_the_section);
  RUN(a_sample_with_a_new_media_type_is_filled_in_the_negotiated_format);
  CHECK(DllCanUnloadNow() == S_OK);
  return TEST_EXIT_CODE();
}
