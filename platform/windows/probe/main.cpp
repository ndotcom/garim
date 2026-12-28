// SPDX-License-Identifier: GPL-3.0-or-later
//
// garim-camera-probe [--placeholder | --host-frames N --host-exe <exe>]
// [--report-timing] [--frames N] [--list]: finds "Garim Camera" among the
// video input devices as a consumer does, and pulls frames through
// DirectShow graphs into the probe's own sink, one pass per behaviour. It
// prints one line per pass with counters and timings only; no frame is kept.
// This is where the real-time checks live (they need a clock and a
// registered filter, so they are not unit tests).
//
// --placeholder (the default) runs the passes with no host and no readers
// table: every sample of a running graph must be the "Garim is not running"
// picture (README.md, "Host absence"); a sample filled while the graph was
// paused is the neutral frame. --host-frames N starts the test host
// (`section_host --pattern`, given by --host-exe) for each pass that needs
// one: per format at least N of its frames, then the passes in which the
// filter must let go of the section (the name goes when the host exits)
// and read a new host again, then the passes on the readers table, which
// read the count the test host prints at its exit (`section_host --expect`,
// content only: the values reached, never when). --child-reader is the
// probe started by itself as a reader process that one of those passes
// kills. --report-timing prints the checks that depend
// on the machine's scheduling (cadence, intervals, skipped ticks, distance
// from stream time, Stop's duration) without failing on them; content and
// state are judged as always. With a host, the picture may come before a
// pass's first host frame (the reader can open before the test host has
// made its names), and never after one within a pass: every pass is far
// shorter than the start-up allowance (10 s), which runs from the last
// host frame.
//
// Exit: 0 every pass ok; 1 a pass failed its checks; 2 no Garim Camera
// device; 3 a COM or graph call failed (the call and its HRESULT are
// printed); 64 bad arguments.

#include "com_util.h"
#include "frame_source.h"
#include "garim_transport.h"
#include "identity.h"
#include "media_types.h"
#include "sink.h"

#include <ks.h>
#include <ksmedia.h>
#include <uuids.h>

#include <atomic>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cwchar>
#include <string>

using namespace garim;
using garim::probe::Sink;
using garim::probe::SinkOptions;
using garim::probe::SinkStats;

namespace {

// Microsoft's Null Renderer (qedit.dll), declared here because qedit.h is
// no longer in the SDK.
constexpr CLSID kNullRenderer = {
    0xc1f400a4,
    0x3f08,
    0x11d3,
    {0x9f, 0x0b, 0x00, 0x60, 0x08, 0x03, 0x9e, 0x37}};

enum class Outcome { Ok, Failed, ComError };

constexpr DWORD kTimeoutMs = 20000;
uint64_t g_frames = 300;
// 0: no host, every sample the "not running" picture. Else the host frames
// wanted per format.
uint64_t g_host_frames = 0;
// The test host the probe starts in host mode (section_host.exe).
const wchar_t *g_host_exe = nullptr;
// Report cadence, intervals, skipped ticks and stream-time distance without
// failing on them: the checks that depend on the machine's scheduling.
// CI passes it; on the guest the probe runs without it.
bool g_report_timing = false;
// --child-reader: the probe started by itself as a reader process that
// a_killed_readers_record_is_freed ends.
bool g_child_reader = false;

// A timing check: holds, or is only reported under --report-timing.
bool timing_ok(bool ok) { return ok || g_report_timing; }

const char *architecture() {
#if defined(_M_ARM64)
  return "arm64";
#elif defined(_M_X64)
  return "x64";
#elif defined(_M_IX86)
  return "x86";
#else
  return "unknown";
#endif
}

// Prints a failed call; true when `hr` succeeded.
bool call(const char *what, HRESULT hr) {
  if (FAILED(hr)) {
    std::printf("  call %s failed: 0x%08lx\n", what,
                static_cast<unsigned long>(hr));
  }
  return SUCCEEDED(hr);
}

int64_t qpc_now() {
  LARGE_INTEGER now;
  QueryPerformanceCounter(&now);
  return now.QuadPart;
}

// Waits up to `ms`, dispatching window messages as an STA must.
bool pump_until(HANDLE event, DWORD ms) {
  const ULONGLONG end = GetTickCount64() + ms;
  for (;;) {
    const ULONGLONG now = GetTickCount64();
    const DWORD left = now >= end ? 0 : static_cast<DWORD>(end - now);
    const DWORD count = event == nullptr ? 0 : 1;
    const DWORD r =
        MsgWaitForMultipleObjects(count, &event, FALSE, left, QS_ALLINPUT);
    if (count == 1 && r == WAIT_OBJECT_0) {
      return true;
    }
    if (r == WAIT_OBJECT_0 + count) {
      MSG msg;
      while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
        DispatchMessageW(&msg);
      }
      continue;
    }
    return false; // timeout or failure
  }
}

void read_property(IPropertyBag *bag, const wchar_t *name, wchar_t *buffer,
                   size_t size) {
  VARIANT value;
  VariantInit(&value);
  buffer[0] = L'\0';
  if (SUCCEEDED(bag->Read(name, &value, nullptr)) && value.vt == VT_BSTR) {
    wcsncpy_s(buffer, size, value.bstrVal, _TRUNCATE);
  }
  VariantClear(&value);
}

// Lists the video input devices and returns the moniker of Garim Camera.
// S_FALSE when it is not among them.
HRESULT find_camera(ComPtr<IMoniker> &camera) {
  ComPtr<ICreateDevEnum> devices;
  ComPtr<IEnumMoniker> monikers;
  HRESULT hr = CoCreateInstance(CLSID_SystemDeviceEnum, nullptr,
                                CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&devices));
  if (!call("CoCreateInstance(SystemDeviceEnum)", hr)) {
    return hr;
  }
  hr = devices->CreateClassEnumerator(CLSID_VideoInputDeviceCategory, &monikers,
                                      0);
  if (hr != S_OK) {
    return call("CreateClassEnumerator", hr) ? S_FALSE : hr;
  }
  ComPtr<IMoniker> moniker;
  while (monikers->Next(1, &moniker, nullptr) == S_OK) {
    ComPtr<IPropertyBag> bag;
    if (SUCCEEDED(
            moniker->BindToStorage(nullptr, nullptr, IID_PPV_ARGS(&bag)))) {
      wchar_t name[128], path[256], clsid[64];
      read_property(bag.Get(), L"FriendlyName", name, _countof(name));
      read_property(bag.Get(), L"DevicePath", path, _countof(path));
      read_property(bag.Get(), L"CLSID", clsid, _countof(clsid));
      std::printf("device: \"%ls\" DevicePath \"%ls\" CLSID %ls\n", name, path,
                  clsid);
      if (wcscmp(name, kFriendlyName) == 0 && !camera) {
        camera = moniker;
      }
    }
    moniker.Reset();
  }
  return camera ? S_OK : S_FALSE;
}

// The capture pin as Chromium finds it: an output pin whose category is
// PIN_CATEGORY_CAPTURE.
HRESULT capture_pin(IBaseFilter *filter, ComPtr<IPin> &out) {
  ComPtr<IEnumPins> pins;
  HRESULT hr = filter->EnumPins(&pins);
  if (FAILED(hr)) {
    return hr;
  }
  ComPtr<IPin> pin;
  while (pins->Next(1, &pin, nullptr) == S_OK) {
    PIN_DIRECTION direction;
    ComPtr<IKsPropertySet> props;
    GUID category = GUID_NULL;
    DWORD returned = 0;
    if (SUCCEEDED(pin->QueryDirection(&direction)) &&
        direction == PINDIR_OUTPUT && SUCCEEDED(pin.As(&props)) &&
        SUCCEEDED(props->Get(AMPROPSETID_Pin, AMPROPERTY_PIN_CATEGORY, nullptr,
                             0, &category, sizeof(category), &returned)) &&
        returned == sizeof(GUID) && category == PIN_CATEGORY_CAPTURE) {
      out = pin;
      return S_OK;
    }
    pin.Reset();
  }
  return VFW_E_NOT_FOUND;
}

HRESULT new_camera(IMoniker *moniker, ComPtr<IBaseFilter> &camera,
                   ComPtr<IPin> &out) {
  HRESULT hr = moniker->BindToObject(nullptr, nullptr, IID_PPV_ARGS(&camera));
  if (!call("BindToObject", hr)) {
    return hr;
  }
  hr = capture_pin(camera.Get(), out);
  call("find capture pin", hr);
  return hr;
}

// One graph: the camera, the sink and their connection.
struct Graph {
  ComPtr<IGraphBuilder> graph;
  ComPtr<IMediaControl> control;
  ComPtr<IBaseFilter> camera;
  ComPtr<IPin> out;
  ComPtr<Sink> sink;
};

// `interval` 0: the listed one.
HRESULT set_caps(IPin *out, int index, REFERENCE_TIME interval = 0) {
  ComPtr<IAMStreamConfig> config;
  HRESULT hr = out->QueryInterface(IID_PPV_ARGS(&config));
  if (!call("IAMStreamConfig", hr)) {
    return hr;
  }
  MediaTypePtr type;
  VIDEO_STREAM_CONFIG_CAPS caps{};
  hr =
      config->GetStreamCaps(index, type.put(), reinterpret_cast<BYTE *>(&caps));
  if (!call("GetStreamCaps", hr)) {
    return hr;
  }
  if (interval != 0) {
    reinterpret_cast<VIDEOINFOHEADER *>(type.get()->pbFormat)->AvgTimePerFrame =
        interval;
  }
  hr = config->SetFormat(type.get());
  call("SetFormat", hr);
  return hr;
}

// caps_index < 0: no SetFormat. intelligent: IGraphBuilder::Connect rather
// than ConnectDirect. interval: the frame interval SetFormat asks for (0:
// the listed one).
HRESULT build_graph(IMoniker *moniker, const SinkOptions &options,
                    int caps_index, bool intelligent, Graph &g,
                    REFERENCE_TIME interval = 0) {
  HRESULT hr = CoCreateInstance(CLSID_FilterGraph, nullptr,
                                CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&g.graph));
  if (!call("CoCreateInstance(FilterGraph)", hr) ||
      FAILED(hr = new_camera(moniker, g.camera, g.out))) {
    return hr;
  }
  if (caps_index >= 0 &&
      FAILED(hr = set_caps(g.out.Get(), caps_index, interval))) {
    return hr;
  }
  g.sink.Attach(Sink::create(options));
  if (!g.sink) {
    return E_OUTOFMEMORY;
  }
  if (!call("AddFilter(camera)",
            hr = g.graph->AddFilter(g.camera.Get(), kFriendlyName)) ||
      !call("AddFilter(sink)",
            hr = g.graph->AddFilter(g.sink.Get(), L"Sink"))) {
    return hr;
  }
  hr = intelligent
           ? g.graph->Connect(g.out.Get(), g.sink->input())
           : g.graph->ConnectDirect(g.out.Get(), g.sink->input(), nullptr);
  if (!call(intelligent ? "Connect" : "ConnectDirect", hr)) {
    return hr;
  }
  hr = g.graph.As(&g.control);
  call("IMediaControl", hr);
  return hr;
}

HRESULT tear_down(Graph &g) {
  HRESULT hr = S_OK;
  if (g.control) {
    call("Stop", hr = g.control->Stop());
  }
  if (g.out) {
    g.out->Disconnect();
  }
  if (g.sink) {
    g.sink->input()->Disconnect();
  }
  if (g.graph) {
    if (g.camera) {
      g.graph->RemoveFilter(g.camera.Get());
    }
    if (g.sink) {
      g.graph->RemoveFilter(g.sink.Get());
    }
  }
  g = Graph{};
  return hr;
}

bool wait_frames(Sink *sink, uint64_t frames) {
  sink->set_frame_target(frames);
  return pump_until(sink->target_event(), kTimeoutMs);
}

// IPin::QueryAccept while the stream's allocator is committed: the
// connection's own type S_OK, another format at its interval S_FALSE
// (README.md, "Behaviour"). A content check: it holds under
// --report-timing.
bool admits_only_the_stream(IPin *out) {
  AM_MEDIA_TYPE own{};
  if (FAILED(out->ConnectionMediaType(&own))) {
    return false;
  }
  const bool own_ok = out->QueryAccept(&own) == S_OK;
  const REFERENCE_TIME interval =
      reinterpret_cast<const VIDEOINFOHEADER *>(own.pbFormat)->AvgTimePerFrame;
  AM_MEDIA_TYPE other{};
  VIDEOINFOHEADER header{};
  fill_media_type(own.subtype == info(Format::YUY2).subtype ? Format::I420
                                                            : Format::YUY2,
                  interval, other, header);
  free_media_type_contents(own);
  return own_ok && out->QueryAccept(&other) == S_FALSE;
}

// The checks of a streamed pass with no host. `timed`: the graph had a
// clock, so every sample must carry a start time near stream time.
// `paused`: the graph was paused, and a sample filled while paused (a thread
// that had left GetBuffer when Pause came) is the neutral frame, never the
// picture; every other sample is the picture.
bool judge(const char *name, const SinkStats &s, uint64_t wanted,
           REFERENCE_TIME interval, bool timed, bool paused = false) {
  const double interval_ms = static_cast<double>(interval) / 10000.0;
  const char *why = nullptr;
  if (s.frames < wanted) {
    why = "too few frames in time";
  } else if (s.repeated != 0) {
    why = "repeated ticks";
  } else if (s.size_bad + s.picture_bad + s.host_frames != 0 ||
             (!paused && s.placeholders != 0) || s.not_running == 0) {
    why = "wrong size, or not the \"not running\" picture";
  } else if (s.jumped > s.skipped_ticks) {
    why = "more jumps than skipped ticks";
  } else if (!timing_ok(s.skipped_ticks <= (s.frames + 99) / 100)) {
    // Consistent bookkeeping is not enough: a steady stream skips at most
    // one tick per hundred frames (rounded up).
    why = "more than one skipped tick per hundred frames";
  } else if (!timing_ok(s.interval_median_ms >= interval_ms * 0.9 &&
                        s.interval_median_ms <= interval_ms * 1.11)) {
    why = "median interval out of range";
  } else if (s.no_media_time != 0) {
    why = "samples without media time";
  } else if (timed && (s.no_time != 0 || !s.clock_checked)) {
    why = "samples without time";
  } else if (timed && (s.negative_time != 0 || s.not_increasing != 0)) {
    why = "negative or non-increasing start times";
  } else if (timed &&
             !timing_ok(s.lag_max <= 10000000 && s.lead_max <= interval)) {
    why = "start time too far from stream time";
  } else if (s.blocked_timeouts != 0) {
    why = "sink stayed blocked";
  }
  std::printf("pass %s: %llu frames, interval median %.1f ms (min %.1f, max "
              "%.1f), advanced %llu, repeated %llu, jumped %llu, skipped "
              "ticks %llu, not running %llu, neutral %llu, picture bad %llu, "
              "ts lead max %.1f ms lag max %.1f ms: %s%s\n",
              name, static_cast<unsigned long long>(s.frames),
              s.interval_median_ms, s.interval_min_ms, s.interval_max_ms,
              static_cast<unsigned long long>(s.advanced),
              static_cast<unsigned long long>(s.repeated),
              static_cast<unsigned long long>(s.jumped),
              static_cast<unsigned long long>(s.skipped_ticks),
              static_cast<unsigned long long>(s.not_running),
              static_cast<unsigned long long>(s.placeholders),
              static_cast<unsigned long long>(s.picture_bad),
              static_cast<double>(s.lead_max) / 10000.0,
              static_cast<double>(s.lag_max) / 10000.0, why ? "FAILED: " : "ok",
              why ? why : "");
  return why == nullptr;
}

// Passes 1 to 3, 5 and 6: one graph, one run of g_frames.
Outcome stream_pass(const char *name, IMoniker *moniker,
                    const SinkOptions &options, int caps_index,
                    bool intelligent) {
  Graph g;
  if (FAILED(build_graph(moniker, options, caps_index, intelligent, g)) ||
      !call("Run", g.control->Run())) {
    tear_down(g);
    return Outcome::ComError;
  }
  wait_frames(g.sink.Get(), g_frames);
  const bool strict = admits_only_the_stream(g.out.Get());
  const SinkStats stats = g.sink->stats();
  Format format = Format::I420;
  g.sink->connected_format(format);
  if (FAILED(tear_down(g))) {
    return Outcome::ComError;
  }
  std::printf("  (%s negotiated; QueryAccept while running admits only the "
              "stream's type %d)\n",
              format == Format::I420   ? "I420"
              : format == Format::YUY2 ? "YUY2"
                                       : "NV12",
              strict);
  return judge(name, stats, g_frames, kDefaultInterval, true) && strict
             ? Outcome::Ok
             : Outcome::Failed;
}

// Pass 4: three cycles of Run, 30 frames, Stop in one graph (OBS issue 8057
// was "one frame, then nothing").
Outcome restart_pass(IMoniker *moniker) {
  Graph g;
  if (FAILED(build_graph(moniker, {}, -1, false, g))) {
    tear_down(g);
    return Outcome::ComError;
  }
  bool ok = true;
  for (int cycle = 1; cycle <= 3; ++cycle) {
    g.sink->reset_stats();
    if (!call("Run", g.control->Run())) {
      tear_down(g);
      return Outcome::ComError;
    }
    wait_frames(g.sink.Get(), 30);
    const SinkStats stats = g.sink->stats();
    if (!call("Stop", g.control->Stop())) {
      tear_down(g);
      return Outcome::ComError;
    }
    char name[32];
    std::snprintf(name, sizeof(name), "restart %d", cycle);
    ok = judge(name, stats, 30, kDefaultInterval, true) && ok;
  }
  return FAILED(tear_down(g)) ? Outcome::ComError
         : ok                 ? Outcome::Ok
                              : Outcome::Failed;
}

// Pass 7: Run -> Pause -> Run -> Stop against a sink that blocks while
// paused, as a renderer does. No sample may arrive while paused, the
// camera must answer VFW_S_CANT_CUE, and frames resume after Run.
Outcome pause_pass(IMoniker *moniker) {
  SinkOptions options;
  options.block_while_paused = true;
  Graph g;
  if (FAILED(build_graph(moniker, options, -1, false, g)) ||
      !call("Run", g.control->Run())) {
    tear_down(g);
    return Outcome::ComError;
  }
  wait_frames(g.sink.Get(), 30);
  if (!call("Pause", g.control->Pause())) {
    tear_down(g);
    return Outcome::ComError;
  }
  pump_until(nullptr, 200); // a Receive under way when Pause came may land
  const uint64_t at_pause = g.sink->stats().frames;
  pump_until(nullptr, 1000);
  const uint64_t after_pause = g.sink->stats().frames;
  FILTER_STATE state = State_Stopped;
  const HRESULT cant_cue = g.camera->GetState(0, &state);
  if (!call("Run", g.control->Run())) {
    tear_down(g);
    return Outcome::ComError;
  }
  wait_frames(g.sink.Get(), after_pause + 30);
  const SinkStats stats = g.sink->stats();
  if (FAILED(tear_down(g))) {
    return Outcome::ComError;
  }
  std::printf("  paused: %llu frames in 1 s, GetState 0x%08lx state %d\n",
              static_cast<unsigned long long>(after_pause - at_pause),
              static_cast<unsigned long>(cant_cue), static_cast<int>(state));
  const bool ok =
      judge("pause", stats, after_pause + 30, kDefaultInterval, true, true) &&
      after_pause == at_pause && cant_cue == VFW_S_CANT_CUE &&
      state == State_Paused;
  if (!ok) {
    std::printf("pass pause: FAILED\n");
  }
  return ok ? Outcome::Ok : Outcome::Failed;
}

// Pass 8: Run -> Pause -> Stop: the parked thread must take the stop.
Outcome pause_stop_pass(IMoniker *moniker) {
  Graph g;
  if (FAILED(build_graph(moniker, {}, -1, false, g)) ||
      !call("Run", g.control->Run())) {
    tear_down(g);
    return Outcome::ComError;
  }
  wait_frames(g.sink.Get(), 10);
  if (!call("Pause", g.control->Pause())) {
    tear_down(g);
    return Outcome::ComError;
  }
  pump_until(nullptr, 300);
  const int64_t before = qpc_now();
  const HRESULT hr = g.control->Stop();
  const int64_t after = qpc_now();
  g.control.Reset();
  tear_down(g);
  LARGE_INTEGER frequency;
  QueryPerformanceFrequency(&frequency);
  const double ms = static_cast<double>(after - before) * 1000.0 /
                    static_cast<double>(frequency.QuadPart);
  const bool ok = SUCCEEDED(hr) && timing_ok(ms < 1000.0);
  std::printf("pass pause-stop: Stop 0x%08lx after %.1f ms: %s\n",
              static_cast<unsigned long>(hr), ms, ok ? "ok" : "FAILED");
  return ok ? Outcome::Ok : Outcome::Failed;
}

struct StopCall {
  IBaseFilter *camera;
  std::atomic<bool> calling{false}; // set just before Stop is called
  std::atomic<int64_t> returned{0};
};

DWORD WINAPI call_stop(void *arg) {
  auto *stop = static_cast<StopCall *>(arg);
  stop->calling = true;
  stop->camera->Stop();
  stop->returned = qpc_now();
  return 0;
}

// The loaded camera DLL's name, or null when none is loaded.
const wchar_t *loaded_camera_dll(HMODULE &dll) {
  for (const wchar_t *name :
       {L"garim-camera-arm64x.dll", L"garim-camera-x64.dll",
        L"garim-camera-x86.dll", L"garim-camera-arm64.dll"}) {
    dll = GetModuleHandleW(name);
    if (dll != nullptr) {
      return name;
    }
  }
  return nullptr;
}

// DllCanUnloadNow of the loaded camera DLL; E_FAIL when none is loaded.
HRESULT dll_can_unload_now() {
  HMODULE dll = nullptr;
  if (loaded_camera_dll(dll) == nullptr) {
    return E_FAIL;
  }
  using CanUnloadNow = HRESULT(STDAPICALLTYPE *)();
  auto can_unload = reinterpret_cast<CanUnloadNow>(
      reinterpret_cast<void *>(GetProcAddress(dll, "DllCanUnloadNow")));
  return can_unload == nullptr ? E_FAIL : can_unload();
}

bool camera_can_unload() {
  HMODULE dll = nullptr;
  const wchar_t *name = loaded_camera_dll(dll);
  if (name == nullptr) {
    std::printf("  no garim-camera DLL loaded\n");
    return false;
  }
  const HRESULT hr = dll_can_unload_now();
  std::printf("  %ls DllCanUnloadNow 0x%08lx\n", name,
              static_cast<unsigned long>(hr));
  return hr == S_OK;
}

// Pass 9, no graph and no clock: the sink holds a Receive, Stop is called
// from another thread and must not return before that Receive does. Then,
// with every object released, the DLL must agree to unload.
Outcome stop_waits_pass(IMoniker *moniker) {
  bool ok = false;
  {
    ComPtr<IBaseFilter> camera;
    ComPtr<IPin> out;
    ComPtr<Sink> sink;
    sink.Attach(Sink::create({}));
    if (!sink || FAILED(new_camera(moniker, camera, out)) ||
        !call("Connect", out->Connect(sink->input(), nullptr)) ||
        !call("sink Run", sink->Run(0)) || !call("Run", camera->Run(0))) {
      return Outcome::ComError;
    }
    wait_frames(sink.Get(), 10);
    sink->hold_next_receive();
    const bool held = WaitForSingleObject(sink->held_event(), 5000) == 0;
    StopCall stop{camera.Get()};
    UniqueHandle thread(CreateThread(nullptr, 0, call_stop, &stop, 0, nullptr));
    Sleep(300);
    const bool stop_waited = stop.returned.load() == 0;
    // Stop counts the stream as ended only after the join, so while it
    // waits the pin still admits only the stream's type. The ask is made
    // while Stop is provably in progress: called before the ask, and not
    // returned after it.
    const bool stop_called = stop.calling.load();
    const bool refused = admits_only_the_stream(out.Get());
    const bool still_waiting = stop.returned.load() == 0;
    const bool strict = stop_called && still_waiting && refused;
    sink->release_hold();
    const bool joined =
        thread && WaitForSingleObject(thread.get(), 5000) == WAIT_OBJECT_0;
    const bool order =
        joined && stop.returned.load() >= sink->last_receive_return_qpc();
    out->Disconnect();
    sink->input()->Disconnect();
    std::printf("  held %d, Stop still waiting after 300 ms %d, asked while "
                "Stop in progress (called %d, not returned after the ask %d, "
                "only the stream's type admitted %d), joined %d, Stop "
                "returned after Receive %d\n",
                held, stop_waited, stop_called, still_waiting, refused, joined,
                order);
    ok = held && stop_waited && strict && joined && order;
  }
  const bool unload = camera_can_unload();
  std::printf("pass stop-waits: %s\n", ok && unload ? "ok" : "FAILED");
  return ok && unload ? Outcome::Ok : Outcome::Failed;
}

// Pass 10: Microsoft's Null Renderer as an independent reader.
Outcome null_renderer_pass(IMoniker *moniker) {
  ComPtr<IBaseFilter> renderer;
  HRESULT hr = CoCreateInstance(kNullRenderer, nullptr, CLSCTX_INPROC_SERVER,
                                IID_PPV_ARGS(&renderer));
  if (hr == REGDB_E_CLASSNOTREG) {
    std::printf("pass null-renderer: skipped, not registered\n");
    return Outcome::Ok;
  }
  ComPtr<IGraphBuilder> graph;
  ComPtr<IBaseFilter> camera;
  ComPtr<IPin> out;
  ComPtr<IEnumPins> pins;
  ComPtr<IPin> in;
  ComPtr<IMediaControl> control;
  if (!call("CoCreateInstance(NullRenderer)", hr) ||
      !call("CoCreateInstance(FilterGraph)",
            CoCreateInstance(CLSID_FilterGraph, nullptr, CLSCTX_INPROC_SERVER,
                             IID_PPV_ARGS(&graph))) ||
      FAILED(new_camera(moniker, camera, out)) ||
      !call("AddFilter", graph->AddFilter(camera.Get(), kFriendlyName)) ||
      !call("AddFilter", graph->AddFilter(renderer.Get(), L"Null")) ||
      !call("EnumPins", renderer->EnumPins(&pins)) ||
      pins->Next(1, &in, nullptr) != S_OK ||
      !call("ConnectDirect",
            graph->ConnectDirect(out.Get(), in.Get(), nullptr)) ||
      !call("IMediaControl", graph.As(&control)) ||
      !call("Run", control->Run())) {
    return Outcome::ComError;
  }
  pump_until(nullptr, 2000);
  OAFilterState state = State_Stopped;
  const HRESULT got = control->GetState(1000, &state);
  // A renderer built on the base classes reports the frames it rendered
  // through IQualProp. If this one lacks it, only the running state and
  // the connection can be asserted, and the line says so.
  ComPtr<IQualProp> quality;
  int drawn = -1;
  const bool counted =
      SUCCEEDED(renderer->QueryInterface(
          IID_IQualProp, reinterpret_cast<void **>(quality.GetAddressOf()))) &&
      SUCCEEDED(quality->get_FramesDrawn(&drawn));
  call("Stop", control->Stop());
  const bool ok =
      SUCCEEDED(got) && state == State_Running && (!counted || drawn > 0);
  if (counted) {
    std::printf("pass null-renderer: GetState 0x%08lx state %ld, %d frames "
                "drawn in 2 s: %s\n",
                static_cast<unsigned long>(got), static_cast<long>(state),
                drawn, ok ? "ok" : "FAILED");
  } else {
    std::printf("pass null-renderer: GetState 0x%08lx state %ld, no frame "
                "count (no IQualProp; running state only): %s\n",
                static_cast<unsigned long>(got), static_cast<long>(state),
                ok ? "ok" : "FAILED");
  }
  return ok ? Outcome::Ok : Outcome::Failed;
}

// Runs the camera straight into `sink` without a graph or clock; the caller
// stops it. ComError when a call fails.
bool start_direct(IMoniker *moniker, Sink *sink, ComPtr<IBaseFilter> &camera,
                  ComPtr<IPin> &out) {
  return SUCCEEDED(new_camera(moniker, camera, out)) &&
         call("Connect", out->Connect(sink->input(), nullptr)) &&
         call("sink Run", sink->Run(0)) && call("Run", camera->Run(0));
}

// deliver_refuses_short_sample: the sink's allocator claims the picture's
// size but hands out samples one byte short. The filter must not call
// Receive, must not write past the sample (a guard region follows it), and
// its stream must end after the first such sample.
Outcome short_sample_pass(IMoniker *moniker) {
  SinkOptions options;
  options.allocator_fault = garim::probe::AllocatorFault::ShortSamples;
  ComPtr<Sink> sink;
  sink.Attach(Sink::create(options));
  ComPtr<IBaseFilter> camera;
  ComPtr<IPin> out;
  if (!sink || !start_direct(moniker, sink.Get(), camera, out)) {
    return Outcome::ComError;
  }
  pump_until(nullptr, 1000);
  const garim::probe::FaultReport report = sink->fault_report();
  const uint64_t frames = sink->stats().frames;
  camera->Stop();
  out->Disconnect();
  sink->input()->Disconnect();
  const bool ok =
      frames == 0 && report.guard_intact && report.get_buffer_calls == 1;
  std::printf("pass short-sample: %llu Receive calls, %llu GetBuffer calls, "
              "guard intact %d: %s\n",
              static_cast<unsigned long long>(frames),
              static_cast<unsigned long long>(report.get_buffer_calls),
              report.guard_intact, ok ? "ok" : "FAILED");
  return ok ? Outcome::Ok : Outcome::Failed;
}

// Receive answers S_FALSE (flushing) for the first 30 frames: delivery goes
// on, and the frames keep advancing.
Outcome receive_false_pass(IMoniker *moniker) {
  SinkOptions options;
  options.false_until = 30;
  Graph g;
  if (FAILED(build_graph(moniker, options, -1, false, g)) ||
      !call("Run", g.control->Run())) {
    tear_down(g);
    return Outcome::ComError;
  }
  wait_frames(g.sink.Get(), 90);
  const SinkStats stats = g.sink->stats();
  if (FAILED(tear_down(g))) {
    return Outcome::ComError;
  }
  return judge("receive-s-false", stats, 90, kDefaultInterval, true)
             ? Outcome::Ok
             : Outcome::Failed;
}

double ms_between(int64_t from, int64_t to) {
  LARGE_INTEGER frequency;
  QueryPerformanceFrequency(&frequency);
  return static_cast<double>(to - from) * 1000.0 /
         static_cast<double>(frequency.QuadPart);
}

// Receive answers E_FAIL for frame 10: the stream ends there (the count
// stays at 10). Pause and Run then start a new stream (no stale thread
// handle), and Stop returns promptly.
Outcome receive_fail_pass(IMoniker *moniker) {
  SinkOptions options;
  options.fail_at = 10;
  Graph g;
  if (FAILED(build_graph(moniker, options, -1, false, g)) ||
      !call("Run", g.control->Run())) {
    tear_down(g);
    return Outcome::ComError;
  }
  wait_frames(g.sink.Get(), 10);
  pump_until(nullptr, 1000);
  const uint64_t stalled = g.sink->stats().frames;
  if (!call("Pause", g.control->Pause()) || !call("Run", g.control->Run())) {
    tear_down(g);
    return Outcome::ComError;
  }
  const bool resumed = wait_frames(g.sink.Get(), stalled + 30);
  const int64_t before = qpc_now();
  const HRESULT stop = g.control->Stop();
  const double stop_ms = ms_between(before, qpc_now());
  g.control.Reset();
  tear_down(g);
  const bool ok = stalled == 10 && resumed && SUCCEEDED(stop) &&
                  timing_ok(stop_ms < 1000.0);
  std::printf("pass receive-fail: %llu frames then stalled, resumed after "
              "Pause and Run %d, Stop 0x%08lx after %.1f ms: %s\n",
              static_cast<unsigned long long>(stalled), resumed,
              static_cast<unsigned long>(stop), stop_ms, ok ? "ok" : "FAILED");
  return ok ? Outcome::Ok : Outcome::Failed;
}

// The sink calls the camera's Stop from inside the first Receive, on the
// streaming thread. That Stop must return (it cannot join its own thread),
// the stream must end, and a later Run must stream again from one thread
// only (no repeated or jumped frames). If Stop never returns the streaming
// thread is stuck for good, so the probe reports and exits at once.
Outcome stop_in_receive_pass(IMoniker *moniker) {
  ComPtr<IBaseFilter> camera;
  ComPtr<IPin> out;
  if (FAILED(new_camera(moniker, camera, out))) {
    return Outcome::ComError;
  }
  SinkOptions options;
  options.stop_in_receive = camera.Get();
  // The sink asks the pin just before its Stop (still streaming: strict)
  // and after it returned (stopped and decommitted: lenient).
  options.asking.pin = out.Get();
  options.asking.around_stop_in_receive = true;
  ComPtr<Sink> sink;
  sink.Attach(Sink::create(options));
  if (!sink || !call("Connect", out->Connect(sink->input(), nullptr)) ||
      !call("sink Run", sink->Run(0)) || !call("Run", camera->Run(0))) {
    return Outcome::ComError;
  }
  HRESULT stop = E_FAIL;
  bool returned = false;
  for (int i = 0; i < 40 && !returned; ++i) {
    pump_until(nullptr, 50);
    returned = sink->stopped_in_receive(stop);
  }
  if (!returned) {
    std::printf("pass stop-in-receive: Stop called from Receive did not "
                "return within 2 s: FAILED\n");
    std::printf("garim-camera-probe: exit 1\n");
    ExitProcess(1);
  }
  pump_until(nullptr, 500);
  const garim::probe::AskingReport asked = sink->asking_report();
  const bool strict_before =
      asked.before_stop.own == S_OK && asked.before_stop.other == S_FALSE;
  const bool lenient_after =
      asked.after_stop.own == S_OK && asked.after_stop.other == S_OK;
  const uint64_t after_stop = sink->stats().frames;
  FILTER_STATE state = State_Running;
  camera->GetState(0, &state);
  sink->reset_stats();
  if (!call("Run", camera->Run(0))) {
    return Outcome::ComError;
  }
  const bool resumed = wait_frames(sink.Get(), 30);
  camera->Stop();
  const SinkStats stats = sink->stats();
  sink->disarm_asking();
  out->Disconnect();
  sink->input()->Disconnect();
  // The thread stopped from inside Receive holds a reference to the filter
  // until it has left the filter's code. With every reference of the probe
  // released, DllCanUnloadNow turns S_OK only once that thread has dropped
  // its own: polling it shows the old thread ending.
  sink.Reset(); // first: it points at the camera
  out.Reset();
  camera.Reset();
  HRESULT unload = S_FALSE;
  int waited_ms = 0;
  for (; waited_ms <= 5000; waited_ms += 50) {
    unload = dll_can_unload_now();
    if (unload == S_OK) {
      break;
    }
    pump_until(nullptr, 50);
  }
  const bool ok = SUCCEEDED(stop) && after_stop == 1 &&
                  state == State_Stopped && strict_before && lenient_after &&
                  resumed && stats.repeated == 0 &&
                  timing_ok(stats.jumped == 0) && unload == S_OK;
  std::printf(
      "pass stop-in-receive: Stop 0x%08lx returned, %llu frame, "
      "state %d; QueryAccept strict before that Stop %d, lenient after it "
      "%d; after Run %llu frames, repeated %llu, jumped %llu; "
      "everything released, DllCanUnloadNow 0x%08lx after %d ms: %s\n",
      static_cast<unsigned long>(stop),
      static_cast<unsigned long long>(after_stop), static_cast<int>(state),
      strict_before, lenient_after,
      static_cast<unsigned long long>(stats.frames),
      static_cast<unsigned long long>(stats.repeated),
      static_cast<unsigned long long>(stats.jumped),
      static_cast<unsigned long>(unload), waited_ms, ok ? "ok" : "FAILED");
  return ok ? Outcome::Ok : Outcome::Failed;
}

// Waits until the sink has `wanted` host frames, or `ms`.
bool wait_host_frames(Sink *sink, uint64_t wanted, DWORD ms = kTimeoutMs) {
  const ULONGLONG end = GetTickCount64() + ms;
  while (sink->stats().host_frames < wanted) {
    if (GetTickCount64() >= end) {
      return false;
    }
    pump_until(nullptr, 50);
  }
  return true;
}

// One job for every test host the probe starts: closed by the system when
// the probe exits, it kills them, so none outlives the probe.
HANDLE host_job() {
  static HANDLE job = [] {
    HANDLE made = CreateJobObjectW(nullptr, nullptr);
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    if (made != nullptr &&
        !SetInformationJobObject(made, JobObjectExtendedLimitInformation,
                                 &limits, sizeof(limits))) {
      CloseHandle(made);
      made = nullptr;
    }
    return made;
  }();
  return job;
}

// A child process of the probe (the test host, or the probe itself as a
// reader), in the job, so none outlives the probe; killed when it goes out
// of scope if it has not exited by then. With `capture` its output and
// errors go to a pipe the probe reads (counts and fixed text only).
class Child {
public:
  Child(const wchar_t *line, bool capture) {
    wchar_t copy[1024];
    wcsncpy_s(copy, line, _TRUNCATE);
    STARTUPINFOW startup{};
    startup.cb = sizeof(startup);
    UniqueHandle write;
    if (capture) {
      SECURITY_ATTRIBUTES inherit{sizeof(inherit), nullptr, TRUE};
      HANDLE r = nullptr;
      HANDLE w = nullptr;
      if (!CreatePipe(&r, &w, &inherit, 0)) {
        std::printf("  call CreatePipe failed: %lu\n", GetLastError());
        return;
      }
      read_.reset(r);
      write.reset(w);
      SetHandleInformation(r, HANDLE_FLAG_INHERIT, 0);
      startup.dwFlags = STARTF_USESTDHANDLES;
      startup.hStdOutput = w;
      startup.hStdError = w;
    }
    PROCESS_INFORMATION info{};
    const HANDLE job = host_job();
    if (job == nullptr ||
        !CreateProcessW(nullptr, copy, nullptr, nullptr, capture ? TRUE : FALSE,
                        CREATE_SUSPENDED, nullptr, nullptr, &startup, &info)) {
      std::printf("  call CreateProcess failed: %lu\n", GetLastError());
      return;
    }
    process_.reset(info.hProcess);
    UniqueHandle thread(info.hThread);
    if (!AssignProcessToJobObject(job, info.hProcess)) {
      TerminateProcess(info.hProcess, 1);
      process_.reset();
      return;
    }
    ResumeThread(info.hThread);
  }
  Child(const Child &) = delete;
  Child &operator=(const Child &) = delete;
  ~Child() {
    if (!process_) {
      return;
    }
    DWORD code = STILL_ACTIVE;
    GetExitCodeProcess(process_.get(), &code);
    if (code == STILL_ACTIVE) {
      kill();
    } else if (code != 0 && !read_ && !killed_) {
      // Its own line ("section_host: send: ...") went to the console too.
      std::printf("  child exited with %lu\n", code);
    }
  }
  bool started() const { return static_cast<bool>(process_); }
  // Ends it at once, as a crash would: nothing of its own runs.
  void kill() {
    killed_ = true;
    TerminateProcess(process_.get(), 1);
    WaitForSingleObject(process_.get(), 10000);
  }
  // Waits up to `ms` for it to exit, reading its output meanwhile; its exit
  // code, or STILL_ACTIVE.
  DWORD finish(DWORD ms) {
    const ULONGLONG end = GetTickCount64() + ms;
    DWORD code = STILL_ACTIVE;
    while (GetExitCodeProcess(process_.get(), &code) && code == STILL_ACTIVE &&
           GetTickCount64() < end) {
      drain();
      pump_until(nullptr, 50);
    }
    drain();
    return code;
  }
  // Waits up to `ms` for `text` in its output.
  bool wait_for(const char *text, DWORD ms) {
    const ULONGLONG end = GetTickCount64() + ms;
    for (;;) {
      drain();
      if (std::strstr(output_, text) != nullptr) {
        return true;
      }
      if (GetTickCount64() >= end) {
        return false;
      }
      pump_until(nullptr, 50);
    }
  }
  const char *output() const { return output_; }
  // Whether it has exited, waiting up to `ms`.
  bool exited(DWORD ms) const {
    return process_ && WaitForSingleObject(process_.get(), ms) == WAIT_OBJECT_0;
  }

private:
  // Reads what the pipe holds now, without blocking.
  void drain() {
    DWORD available = 0;
    while (
        read_ &&
        PeekNamedPipe(read_.get(), nullptr, 0, nullptr, &available, nullptr) &&
        available > 0 && used_ + 1 < sizeof(output_)) {
      DWORD got = 0;
      const DWORD room = static_cast<DWORD>(sizeof(output_) - used_ - 1);
      if (!ReadFile(read_.get(), output_ + used_,
                    available < room ? available : room, &got, nullptr) ||
          got == 0) {
        return;
      }
      used_ += got;
      output_[used_] = '\0';
    }
  }

  UniqueHandle process_;
  UniqueHandle read_;
  bool killed_ = false;
  char output_[8192] = {};
  size_t used_ = 0;
};

// `section_host --pattern <frames>`, started for one or more passes and
// killed when it goes out of scope (a host that dies without saying
// "stopping"), if it has not exited by then.
class TestHost {
public:
  explicit TestHost(uint64_t frames)
      : child_(pattern_line(frames).c_str(), false) {}
  bool started() const { return child_.started(); }
  void kill() { child_.kill(); }
  bool exited(DWORD ms) const { return child_.exited(ms); }

private:
  static std::wstring pattern_line(uint64_t frames) {
    return L"\"" + std::wstring(g_host_exe) + L"\" --pattern " +
           std::to_wstring(frames);
  }
  Child child_;
};

// Whether the frames section's name still names an object; the handle
// opened to look is closed at once.
bool frames_name_exists() {
  UniqueHandle section(
      OpenFileMappingW(kFramesAccess, FALSE, GARIM_FRAMES_NAME));
  return static_cast<bool>(section) || GetLastError() != ERROR_FILE_NOT_FOUND;
}

// Host frames a short-lived host writes: about 4 s, then it exits.
constexpr uint64_t kShortHost = 120;

// Waits until the name names nothing: the host has exited and no reader
// holds the section. False after 15 s.
bool wait_name_gone() {
  const ULONGLONG end = GetTickCount64() + 15000;
  while (frames_name_exists()) {
    if (GetTickCount64() >= end) {
      return false;
    }
    pump_until(nullptr, 100);
  }
  return true;
}

// One format while the test host writes: at least g_host_frames of its
// frames, at least two distinct indices, never an index going back, and
// nothing that is neither the host's pattern nor a placeholder. The "not
// running" picture only before the first host frame (the graph may run
// before the test host has made its names); after one, within a pass far
// shorter than the allowance, never. A neutral frame between two host
// frames (allowed only before the first and after the last) is a timing
// check, only printed under --report-timing.
// The graph runs from Stopped, so the pass also shows that a first Run
// reads the section.
Outcome host_pass(const char *name, IMoniker *moniker, int caps_index,
                  const SinkOptions &options = {}) {
  Graph g;
  if (FAILED(build_graph(moniker, options, caps_index, false, g)) ||
      !call("Run", g.control->Run())) {
    tear_down(g);
    return Outcome::ComError;
  }
  wait_host_frames(g.sink.Get(), g_host_frames);
  const bool strict = admits_only_the_stream(g.out.Get());
  const SinkStats s = g.sink->stats();
  if (FAILED(tear_down(g))) {
    return Outcome::ComError;
  }
  const char *why = nullptr;
  if (s.host_frames < g_host_frames) {
    why = "too few host frames in time";
  } else if (s.host_indices < 2) {
    why = "the host's index did not move";
  } else if (s.host_back != 0) {
    why = "the host's index went back";
  } else if (s.size_bad + s.picture_bad + s.repeated != 0) {
    why = "wrong size, an unknown picture, or a repeated tick";
  } else if (s.not_running_after_host != 0) {
    why = "the \"not running\" picture after a host frame";
  } else if (!timing_ok(s.placeholder_between == 0)) {
    why = "a placeholder between host frames";
  } else if (!strict) {
    why = "QueryAccept while running admitted another format";
  }
  std::printf("pass host %s: %llu frames, %llu host frames (%llu indices), "
              "%llu placeholders, %llu not running (%llu after a host frame), "
              "%llu between host frames, skipped ticks %llu, interval median "
              "%.1f ms: %s%s\n",
              name, static_cast<unsigned long long>(s.frames),
              static_cast<unsigned long long>(s.host_frames),
              static_cast<unsigned long long>(s.host_indices),
              static_cast<unsigned long long>(s.placeholders),
              static_cast<unsigned long long>(s.not_running),
              static_cast<unsigned long long>(s.not_running_after_host),
              static_cast<unsigned long long>(s.placeholder_between),
              static_cast<unsigned long long>(s.skipped_ticks),
              s.interval_median_ms, why ? "FAILED: " : "ok", why ? why : "");
  return why == nullptr ? Outcome::Ok : Outcome::Failed;
}

// The three formats, then samples that carry a new media type of another
// format, filled in the negotiated one all the same. One host for all four.
Outcome format_passes(IMoniker *moniker) {
  TestHost host(1200);
  if (!host.started()) {
    return Outcome::ComError;
  }
  SinkOptions typed;
  typed.attach_media_type = true;
  const Outcome outcomes[] = {
      host_pass("i420", moniker, 0),
      host_pass("yuy2", moniker, 1),
      host_pass("nv12", moniker, 2),
      host_pass("new-media-type", moniker, 0, typed),
  };
  for (const Outcome outcome : outcomes) {
    if (outcome != Outcome::Ok) {
      return outcome;
    }
  }
  return Outcome::Ok;
}

// How long a short-lived host is given to finish its frames and exit.
constexpr DWORD kHostExitMs = 30000;

// `exited`: the test host had exited (waited for first, up to kHostExitMs),
// so a host that is slow to finish is told apart from a reader holding
// Frames after it.
void print_lets_go(const char *name, bool fed, bool exited, bool gone) {
  std::printf("pass %s: host frames %d, the host exited %d, the name went "
              "with the host %d: %s\n",
              name, fed, exited, gone, fed && gone ? "ok" : "FAILED");
}

// Run until host frames arrive, then Pause against a sink that blocks in
// Receive while paused. The host exits on its own; the paused filter holds
// nothing, so the name goes with the host.
Outcome pause_lets_go_pass(IMoniker *moniker) {
  TestHost host(kShortHost);
  SinkOptions options;
  options.block_while_paused = true;
  Graph g;
  if (!host.started() || FAILED(build_graph(moniker, options, -1, false, g)) ||
      !call("Run", g.control->Run())) {
    tear_down(g);
    return Outcome::ComError;
  }
  const bool fed = wait_host_frames(g.sink.Get(), 10);
  if (!call("Pause", g.control->Pause())) {
    tear_down(g);
    return Outcome::ComError;
  }
  const bool exited = host.exited(kHostExitMs);
  const bool gone = wait_name_gone();
  if (FAILED(tear_down(g))) {
    return Outcome::ComError;
  }
  print_lets_go("pause-lets-go", fed, exited, gone);
  return fed && gone ? Outcome::Ok : Outcome::Failed;
}

DWORD WINAPI stop_camera(void *camera) {
  static_cast<IBaseFilter *>(camera)->Stop();
  return 0;
}

// No graph: the sink holds a Receive, and Stop, called on another thread,
// joins the streaming thread and so waits for that Receive. It lets go of
// the section before it waits: the name goes with the host meanwhile.
Outcome stop_lets_go_pass(IMoniker *moniker) {
  TestHost host(kShortHost);
  ComPtr<Sink> sink;
  sink.Attach(Sink::create({}));
  ComPtr<IBaseFilter> camera;
  ComPtr<IPin> out;
  if (!host.started() || !sink ||
      !start_direct(moniker, sink.Get(), camera, out)) {
    return Outcome::ComError;
  }
  const bool fed = wait_host_frames(sink.Get(), 10);
  sink->hold_next_receive();
  const bool held = WaitForSingleObject(sink->held_event(), 5000) == 0;
  UniqueHandle stopping(
      CreateThread(nullptr, 0, stop_camera, camera.Get(), 0, nullptr));
  const bool exited = host.exited(kHostExitMs);
  const bool gone = wait_name_gone();
  sink->release_hold();
  const bool joined =
      stopping && WaitForSingleObject(stopping.get(), 10000) == WAIT_OBJECT_0;
  out->Disconnect();
  sink->input()->Disconnect();
  print_lets_go("stop-lets-go", fed && held && joined, exited, gone);
  return fed && held && joined && gone ? Outcome::Ok : Outcome::Failed;
}

// Waits until the host has created the section's name. False after 15 s.
bool wait_name_exists() {
  const ULONGLONG end = GetTickCount64() + 15000;
  while (!frames_name_exists()) {
    if (GetTickCount64() >= end) {
      return false;
    }
    pump_until(nullptr, 50);
  }
  return true;
}

// Receive fails on the fifth host frame, so the filter held the section
// when its stream ended; the graph still runs, and the name must go with
// the host.
Outcome stream_ends_lets_go_pass(IMoniker *moniker) {
  TestHost host(kShortHost);
  SinkOptions options;
  options.fail_at_host_frame = 5;
  Graph g;
  if (!host.started() || !wait_name_exists() ||
      FAILED(build_graph(moniker, options, -1, false, g)) ||
      !call("Run", g.control->Run())) {
    tear_down(g);
    return Outcome::ComError;
  }
  const bool fed = wait_host_frames(g.sink.Get(), 5);
  const bool exited = host.exited(kHostExitMs);
  const bool gone = wait_name_gone();
  if (FAILED(tear_down(g))) {
    return Outcome::ComError;
  }
  print_lets_go("stream-ends-lets-go", fed, exited, gone);
  return fed && gone ? Outcome::Ok : Outcome::Failed;
}

// Paused, the filter holds nothing, so its host can go; a new host's frames
// are read after Run.
Outcome run_after_pause_pass(IMoniker *moniker) {
  Graph g;
  bool fed = false;
  bool exited = false;
  bool gone = false;
  {
    TestHost first(kShortHost);
    if (!first.started() || FAILED(build_graph(moniker, {}, -1, false, g)) ||
        !call("Run", g.control->Run())) {
      tear_down(g);
      return Outcome::ComError;
    }
    fed = wait_host_frames(g.sink.Get(), 10);
    if (!call("Pause", g.control->Pause())) {
      tear_down(g);
      return Outcome::ComError;
    }
    exited = first.exited(kHostExitMs);
    gone = wait_name_gone();
  }
  TestHost second(600);
  g.sink->reset_stats();
  if (!second.started() || !call("Run", g.control->Run())) {
    tear_down(g);
    return Outcome::ComError;
  }
  const bool again = wait_host_frames(g.sink.Get(), 10);
  if (FAILED(tear_down(g))) {
    return Outcome::ComError;
  }
  const bool ok = fed && gone && again;
  std::printf("pass run-after-pause-reads-again: fed %d, the host exited %d, "
              "the name went while paused %d, a new host read after Run %d: "
              "%s\n",
              fed, exited, gone, again, ok ? "ok" : "FAILED");
  return ok ? Outcome::Ok : Outcome::Failed;
}

// The sink calls Stop from inside Receive; the probe calls Run on its own
// thread as soon as that Stop has returned, ten times. Each time host
// frames must follow: a Run right after a Stop leaves the source reading.
Outcome stop_in_receive_then_run_pass(IMoniker *moniker) {
  TestHost host(1200);
  ComPtr<IBaseFilter> camera;
  ComPtr<IPin> out;
  if (!host.started() || FAILED(new_camera(moniker, camera, out))) {
    return Outcome::ComError;
  }
  SinkOptions options;
  options.stop_in_receive = camera.Get();
  ComPtr<Sink> sink;
  sink.Attach(Sink::create(options));
  if (!sink || !call("Connect", out->Connect(sink->input(), nullptr)) ||
      !call("sink Run", sink->Run(0)) || !call("Run", camera->Run(0))) {
    return Outcome::ComError;
  }
  int fed = 0;
  // Whatever the order of the old thread's end and the new Run, once Run
  // has returned the pin admits only the stream's type.
  int strict = 0;
  for (int round = 0; round < 10; ++round) {
    HRESULT stop = E_FAIL;
    const ULONGLONG end = GetTickCount64() + 5000;
    while (!sink->stopped_in_receive(stop) && GetTickCount64() < end) {
      SwitchToThread();
    }
    if (!call("Run", camera->Run(0))) {
      break;
    }
    strict += admits_only_the_stream(out.Get()) ? 1 : 0;
    if (wait_host_frames(sink.Get(), sink->stats().host_frames + 5, 3000)) {
      ++fed;
    }
    sink->rearm_stop_in_receive();
  }
  camera->Stop();
  out->Disconnect();
  sink->input()->Disconnect();
  const bool ok = fed == 10 && strict == 10;
  std::printf("pass stop-in-receive-then-run: host frames after %d of 10 "
              "rounds, QueryAccept strict after Run in %d: %s\n",
              fed, strict, ok ? "ok" : "FAILED");
  return ok ? Outcome::Ok : Outcome::Failed;
}

// --- The readers table: what the host counts (ADR-0021, "Readers") -------

// What `section_host --expect` printed at its exit.
struct HostCount {
  bool found = false;
  unsigned max = 0;
  char last[16] = {};
  char held[8] = {};
  char frees[16] = {};
  DWORD exit = STILL_ACTIVE;
};

// A test host that feeds the pattern and exits once its count has been
// `max` (never more) and then `last`, or fails after `within` seconds.
std::wstring expecting_line(unsigned max, unsigned last, unsigned within) {
  return L"\"" + std::wstring(g_host_exe) + L"\" --pattern 100000 --expect " +
         std::to_wstring(max) + L"," + std::to_wstring(last) + L" --within " +
         std::to_wstring(within);
}

// Waits for the host's exit and reads its line; prints what it printed.
HostCount finish_host(Child &host, DWORD ms) {
  HostCount count;
  count.exit = host.finish(ms);
  for (const char *line = host.output(); *line != '\0';) {
    const char *end = std::strchr(line, '\n');
    const int length = static_cast<int>(end ? end - line : std::strlen(line));
    std::printf("  | %.*s\n", length, line);
    line += length + (end ? 1 : 0);
  }
  const char *at = std::strstr(host.output(), "readers max=");
  count.found =
      at != nullptr &&
      sscanf_s(at, "readers max=%u last=%15s held=%7s frees=%15s", &count.max,
               count.last, static_cast<unsigned>(sizeof(count.last)),
               count.held, static_cast<unsigned>(sizeof(count.held)),
               count.frees, static_cast<unsigned>(sizeof(count.frees))) == 4;
  return count;
}

bool counted(const HostCount &c, unsigned max, const char *last) {
  return c.found && c.exit == 0 && c.max == max &&
         std::strcmp(c.last, last) == 0;
}

void print_count(const char *name, const HostCount &c, bool ok,
                 const char *extra) {
  std::printf("pass %s: %s; host exit %lu, readers max=%u last=%s held=%s "
              "frees=%s: %s\n",
              name, extra, c.exit, c.max, c.last, c.held, c.frees,
              ok ? "ok" : "FAILED");
}

// Time for the watch to scan what changed (it scans at once on Wake, and
// about once a second while a record is claimed). Content is judged, not
// when it arrived.
constexpr DWORD kScanMs = 2500;
// How long a host with an expectation is given after the graph stopped.
constexpr DWORD kExitMs = 30000;

Outcome the_host_counts_one_reader_per_running_graph(IMoniker *moniker) {
  Child host(expecting_line(2, 0, 120).c_str(), true);
  Graph a;
  Graph b;
  if (!host.started() || !wait_name_exists() ||
      FAILED(build_graph(moniker, {}, -1, false, a)) ||
      FAILED(build_graph(moniker, {}, -1, false, b)) ||
      !call("Run", a.control->Run()) || !call("Run", b.control->Run())) {
    tear_down(a);
    tear_down(b);
    return Outcome::ComError;
  }
  const bool fed =
      wait_host_frames(a.sink.Get(), 10) && wait_host_frames(b.sink.Get(), 10);
  pump_until(nullptr, kScanMs);
  if (FAILED(tear_down(a)) || FAILED(tear_down(b))) {
    return Outcome::ComError;
  }
  const HostCount c = finish_host(host, kExitMs);
  const bool ok = fed && counted(c, 2, "0");
  print_count("the_host_counts_one_reader_per_running_graph", c, ok,
              fed ? "two graphs fed" : "two graphs NOT fed");
  return ok ? Outcome::Ok : Outcome::Failed;
}

// One graph counted, then paused (it stays paused): the host's count goes
// to zero. A second host: Run counts it again, and Stop takes it to zero.
Outcome
the_count_returns_to_zero_after_pause_and_after_stop(IMoniker *moniker) {
  Graph g;
  bool fed = false;
  HostCount paused;
  {
    Child host(expecting_line(1, 0, 60).c_str(), true);
    if (!host.started() || !wait_name_exists() ||
        FAILED(build_graph(moniker, {}, -1, false, g)) ||
        !call("Run", g.control->Run())) {
      tear_down(g);
      return Outcome::ComError;
    }
    fed = wait_host_frames(g.sink.Get(), 10);
    pump_until(nullptr, kScanMs);
    if (!call("Pause", g.control->Pause())) {
      tear_down(g);
      return Outcome::ComError;
    }
    paused = finish_host(host, kExitMs);
  }
  Child host(expecting_line(1, 0, 60).c_str(), true);
  g.sink->reset_stats();
  if (!host.started() || !wait_name_exists() ||
      !call("Run", g.control->Run())) {
    tear_down(g);
    return Outcome::ComError;
  }
  const bool again = wait_host_frames(g.sink.Get(), 10);
  pump_until(nullptr, kScanMs);
  if (!call("Stop", g.control->Stop())) {
    tear_down(g);
    return Outcome::ComError;
  }
  const HostCount stopped = finish_host(host, kExitMs);
  tear_down(g);
  const bool pause_ok = fed && counted(paused, 1, "0");
  const bool stop_ok = again && counted(stopped, 1, "0");
  print_count("the_count_returns_to_zero_after_pause_and_after_stop (pause)",
              paused, pause_ok, fed ? "fed" : "NOT fed");
  print_count("the_count_returns_to_zero_after_pause_and_after_stop (stop)",
              stopped, stop_ok, again ? "fed after Run" : "NOT fed after Run");
  return pause_ok && stop_ok ? Outcome::Ok : Outcome::Failed;
}

// A reader process killed outright clears nothing: the host frees its
// record once its heartbeat stood still.
Outcome a_killed_readers_record_is_freed() {
  Child host(expecting_line(1, 0, 60).c_str(), true);
  wchar_t self[MAX_PATH];
  const DWORD length = GetModuleFileNameW(nullptr, self, MAX_PATH);
  if (!host.started() || !wait_name_exists() || length == 0 ||
      length >= MAX_PATH) {
    return Outcome::ComError;
  }
  const std::wstring line = L"\"" + std::wstring(self) + L"\" --child-reader";
  Child reader(line.c_str(), true);
  const bool streaming = reader.wait_for("child: streaming", kTimeoutMs);
  pump_until(nullptr, kScanMs);
  reader.kill();
  const HostCount c = finish_host(host, kExitMs);
  const bool ok = streaming && counted(c, 1, "0") &&
                  std::strcmp(c.frees, "0") != 0 &&
                  std::strcmp(c.frees, "unknown") != 0;
  print_count("a_killed_readers_record_is_freed", c, ok,
              streaming ? "the child read host frames, then was killed"
                        : "the child did NOT stream");
  return ok ? Outcome::Ok : Outcome::Failed;
}

// --child-reader: one graph that reads host frames until it is killed.
int child_reader(IMoniker *moniker) {
  Graph g;
  if (FAILED(build_graph(moniker, {}, -1, false, g)) ||
      !call("Run", g.control->Run())) {
    return 3;
  }
  if (!wait_host_frames(g.sink.Get(), 10)) {
    std::printf("child: no host frames\n");
    return 1;
  }
  std::printf("child: streaming\n");
  pump_until(nullptr, 120000);
  tear_down(g);
  return 0;
}

// The table's tokens and heartbeats, read through a read-only view.
struct TableLook {
  bool read = false;
  uint32_t claimed = 0;
  uint32_t record = 0;
  uint32_t token = 0;
  uint32_t heartbeat = 0;
};

TableLook look_at_table() {
  TableLook look;
  UniqueHandle section(
      OpenFileMappingW(FILE_MAP_READ, FALSE, GARIM_READERS_NAME));
  const auto *view = section
                         ? static_cast<const uint8_t *>(MapViewOfFile(
                               section.get(), FILE_MAP_READ, 0, 0,
                               static_cast<SIZE_T>(GARIM_READERS_SECTION_SIZE)))
                         : nullptr;
  if (view == nullptr) {
    return look;
  }
  look.read = true;
  for (uint32_t i = 0; i < GARIM_RECORD_COUNT; ++i) {
    const uint8_t *record =
        view + GARIM_READERS_HEADER_SIZE + i * GARIM_RECORD_SIZE;
    const auto token = static_cast<uint32_t>(
        ReadAcquire(reinterpret_cast<const volatile LONG *>(
            record + GARIM_RECORD_OFFSET_TOKEN)));
    if (token != 0) {
      ++look.claimed;
      look.record = i;
      look.token = token;
      look.heartbeat = static_cast<uint32_t>(
          ReadAcquire(reinterpret_cast<const volatile LONG *>(
              record + GARIM_RECORD_OFFSET_HEARTBEAT)));
    }
  }
  UnmapViewOfFile(view);
  return look;
}

// At one frame a second the record's heartbeat still moves every quarter
// second: it grows by at least 7 in 3 s (the slices of the frame wait beat,
// not only the ticks), the host never frees it in 20 s (frees=0), and Stop
// clears it.
Outcome a_graph_at_one_frame_a_second_is_never_freed(IMoniker *moniker) {
  Child host(expecting_line(1, 0, 120).c_str(), true);
  Graph g;
  if (!host.started() || !wait_name_exists() ||
      FAILED(build_graph(moniker, {}, 0, false, g, 10000000)) ||
      !call("Run", g.control->Run())) {
    tear_down(g);
    return Outcome::ComError;
  }
  // The heartbeat over 3 s: slices and ticks give about 12, ticks alone
  // about 3, so 7 proves it counts materially more often than once per
  // frame, i.e. the frame wait's slices beat. It does not pin the 250 ms
  // itself: next_slice's unit tests and the constant do. A count, not a
  // cadence, so it holds under --report-timing.
  wait_host_frames(g.sink.Get(), 1);
  const TableLook before = look_at_table();
  pump_until(nullptr, 3000);
  const TableLook after = look_at_table();
  const uint32_t grown = after.heartbeat - before.heartbeat;
  const bool beats = before.read && after.read && before.claimed == 1 &&
                     after.claimed == 1 && before.token == after.token &&
                     grown >= 7;
  pump_until(nullptr, 17000);
  const SinkStats s = g.sink->stats();
  if (FAILED(tear_down(g))) {
    return Outcome::ComError;
  }
  const HostCount c = finish_host(host, kExitMs);
  const bool fed = s.host_frames >= 5;
  const bool ok =
      fed && beats && counted(c, 1, "0") && std::strcmp(c.frees, "0") == 0;
  char extra[128];
  std::snprintf(extra, sizeof(extra),
                "%llu frames in 20 s, %llu host frames, heartbeat +%u in 3 s "
                "(one record, same token %d)",
                static_cast<unsigned long long>(s.frames),
                static_cast<unsigned long long>(s.host_frames), grown,
                before.token == after.token && after.claimed == 1);
  print_count("a_graph_at_one_frame_a_second_is_never_freed", c, ok, extra);
  return ok ? Outcome::Ok : Outcome::Failed;
}

// Under this, from the kill to the new host's first frame the graph shows
// the "not running" picture only when that stretch is at least the
// start-up allowance (10 s, counted from the first host's last frame).
constexpr ULONGLONG kStrictStretchMs = 9000;

// The host is killed while a graph streams; a new host, started at once,
// gets the names (the reader lets go of all three) and feeds and counts
// that same graph. Between the kill and the new host's first frame the
// graph shows the neutral frame, never the picture: judged by content when
// the kill to the new host's tenth frame took less than kStrictStretchMs (1 s
// of margin under the allowance, for a last frame earlier than the kill),
// and as a timing check otherwise, when the picture may be due.
Outcome
a_host_restarted_while_readers_stream_feeds_them_again(IMoniker *moniker) {
  Graph g;
  bool fed = false;
  ULONGLONG killed_at = 0;
  {
    TestHost first(100000);
    if (!first.started() || FAILED(build_graph(moniker, {}, -1, false, g)) ||
        !call("Run", g.control->Run())) {
      tear_down(g);
      return Outcome::ComError;
    }
    fed = wait_host_frames(g.sink.Get(), 10);
    killed_at = GetTickCount64();
    first.kill();
  }
  const bool gone = wait_name_gone();
  // After the first host's frames: only what came after the kill.
  const uint64_t before_reset = g.sink->stats().not_running_after_host;
  g.sink->reset_stats();
  Child second(expecting_line(1, 0, 60).c_str(), true);
  const bool again = second.started() && wait_host_frames(g.sink.Get(), 10);
  const ULONGLONG stretch = GetTickCount64() - killed_at;
  // Since the reset: before the new host's first frame, and after it.
  const uint64_t after_reset = g.sink->stats().not_running;
  pump_until(nullptr, kScanMs);
  if (FAILED(tear_down(g))) {
    return Outcome::ComError;
  }
  const HostCount c = finish_host(second, kExitMs);
  const bool no_picture = before_reset + after_reset == 0;
  const bool ok =
      fed && gone && again && counted(c, 1, "0") &&
      std::strcmp(c.held, "false") == 0 &&
      (stretch < kStrictStretchMs ? no_picture : timing_ok(no_picture));
  char extra[160];
  std::snprintf(extra, sizeof(extra),
                "fed %d, frames name gone %d, the new host fed the graph %d, "
                "\"not running\" samples %llu in %llu ms",
                fed, gone, again,
                static_cast<unsigned long long>(before_reset + after_reset),
                static_cast<unsigned long long>(stretch));
  print_count("a_host_restarted_while_readers_stream_feeds_them_again", c, ok,
              extra);
  return ok ? Outcome::Ok : Outcome::Failed;
}

// Whether `name` names an object now (the handle opened to look is closed
// at once). Frames and Readers are sections, Wake an event.
bool section_exists(const wchar_t *name) {
  UniqueHandle section(OpenFileMappingW(FILE_MAP_READ, FALSE, name));
  return static_cast<bool>(section) || GetLastError() != ERROR_FILE_NOT_FOUND;
}

bool event_exists(const wchar_t *name) {
  UniqueHandle event(OpenEventW(EVENT_MODIFY_STATE, FALSE, name));
  return static_cast<bool>(event) || GetLastError() != ERROR_FILE_NOT_FOUND;
}

bool wait_all_names_gone() {
  const ULONGLONG end = GetTickCount64() + 15000;
  while (section_exists(GARIM_FRAMES_NAME) ||
         section_exists(GARIM_READERS_NAME) || event_exists(GARIM_WAKE_NAME)) {
    if (GetTickCount64() >= end) {
      return false;
    }
    pump_until(nullptr, 100);
  }
  return true;
}

// Paused, the filter holds none of the three objects: a killed host's
// names all go, and a new host gets them, feeds the graph after Run and
// counts it.
Outcome a_paused_graph_does_not_keep_a_new_host_out(IMoniker *moniker) {
  Graph g;
  bool fed = false;
  {
    TestHost first(100000);
    if (!first.started() || FAILED(build_graph(moniker, {}, -1, false, g)) ||
        !call("Run", g.control->Run())) {
      tear_down(g);
      return Outcome::ComError;
    }
    fed = wait_host_frames(g.sink.Get(), 10);
    pump_until(nullptr, 500);
    if (!call("Pause", g.control->Pause())) {
      tear_down(g);
      return Outcome::ComError;
    }
    first.kill();
  }
  const bool gone = wait_all_names_gone();
  Child second(expecting_line(1, 0, 60).c_str(), true);
  g.sink->reset_stats();
  if (!second.started() || !wait_name_exists() ||
      !call("Run", g.control->Run())) {
    tear_down(g);
    return Outcome::ComError;
  }
  const bool again = wait_host_frames(g.sink.Get(), 10);
  pump_until(nullptr, kScanMs);
  if (FAILED(tear_down(g))) {
    return Outcome::ComError;
  }
  const HostCount c = finish_host(second, kExitMs);
  const bool ok = fed && gone && again && counted(c, 1, "0") &&
                  std::strcmp(c.held, "false") == 0;
  char extra[96];
  std::snprintf(
      extra, sizeof(extra),
      "fed %d, all three names gone while paused %d, fed after Run %d", fed,
      gone, again);
  print_count("a_paused_graph_does_not_keep_a_new_host_out", c, ok, extra);
  return ok ? Outcome::Ok : Outcome::Failed;
}

// Ten times the sink calls Stop from inside Receive and the probe calls Run
// at once: the new run's record is the one counted afterwards (one record,
// the same token over 1.5 s while its heartbeat moves), the host counted
// one reader and freed none, and Stop takes the count to zero.
Outcome
a_stop_inside_receive_then_run_keeps_the_new_runs_record(IMoniker *moniker) {
  Child host(expecting_line(1, 0, 120).c_str(), true);
  ComPtr<IBaseFilter> camera;
  ComPtr<IPin> out;
  if (!host.started() || !wait_name_exists() ||
      FAILED(new_camera(moniker, camera, out))) {
    return Outcome::ComError;
  }
  SinkOptions options;
  options.stop_in_receive = camera.Get();
  ComPtr<Sink> sink;
  sink.Attach(Sink::create(options));
  if (!sink || !call("Connect", out->Connect(sink->input(), nullptr)) ||
      !call("sink Run", sink->Run(0)) || !call("Run", camera->Run(0))) {
    return Outcome::ComError;
  }
  int fed = 0;
  for (int round = 0; round < 10; ++round) {
    HRESULT stop = E_FAIL;
    const ULONGLONG end = GetTickCount64() + 5000;
    while (!sink->stopped_in_receive(stop) && GetTickCount64() < end) {
      SwitchToThread();
    }
    if (!call("Run", camera->Run(0))) {
      break;
    }
    if (round < 9) {
      fed += wait_host_frames(sink.Get(), sink->stats().host_frames + 5, 3000)
                 ? 1
                 : 0;
      sink->rearm_stop_in_receive();
    }
  }
  fed +=
      wait_host_frames(sink.Get(), sink->stats().host_frames + 5, 3000) ? 1 : 0;
  pump_until(nullptr, 500);
  const TableLook before = look_at_table();
  pump_until(nullptr, 1500);
  const TableLook after = look_at_table();
  camera->Stop();
  out->Disconnect();
  sink->input()->Disconnect();
  const HostCount c = finish_host(host, kExitMs);
  const bool steady = before.read && after.read && before.claimed == 1 &&
                      after.claimed == 1 && before.token == after.token &&
                      before.record == after.record &&
                      after.heartbeat != before.heartbeat;
  const bool ok = fed == 10 && steady && counted(c, 1, "0") &&
                  std::strcmp(c.frees, "0") == 0;
  char extra[128];
  std::snprintf(extra, sizeof(extra),
                "host frames after %d of 10 rounds, one record kept and "
                "counting %d",
                fed, steady);
  print_count("a_stop_inside_receive_then_run_keeps_the_new_runs_record", c, ok,
              extra);
  return ok ? Outcome::Ok : Outcome::Failed;
}

int exit_code(const Outcome *outcomes, size_t count) {
  int code = 0;
  for (size_t i = 0; i < count; ++i) {
    if (outcomes[i] == Outcome::ComError) {
      code = 3;
    } else if (outcomes[i] == Outcome::Failed && code == 0) {
      code = 1;
    }
  }
  std::printf("garim-camera-probe: exit %d\n", code);
  return code;
}

bool parse_count(const wchar_t *text, uint64_t &out) {
  wchar_t *end = nullptr;
  const unsigned long long n = wcstoull(text, &end, 10);
  if (end == nullptr || *end != L'\0' || n == 0 || n > 100000) {
    return false;
  }
  out = n;
  return true;
}

bool parse(int argc, wchar_t **argv, bool &list) {
  for (int i = 1; i < argc; ++i) {
    if (wcscmp(argv[i], L"--list") == 0) {
      list = true;
    } else if (wcscmp(argv[i], L"--frames") == 0 && i + 1 < argc) {
      if (!parse_count(argv[++i], g_frames)) {
        return false;
      }
    } else if (wcscmp(argv[i], L"--host-frames") == 0 && i + 1 < argc) {
      if (!parse_count(argv[++i], g_host_frames)) {
        return false;
      }
    } else if (wcscmp(argv[i], L"--placeholder") == 0) {
      g_host_frames = 0;
    } else if (wcscmp(argv[i], L"--host-exe") == 0 && i + 1 < argc) {
      g_host_exe = argv[++i];
      // It must fit TestHost's command line with its arguments.
      if (wcslen(g_host_exe) > 900) {
        return false;
      }
    } else if (wcscmp(argv[i], L"--report-timing") == 0) {
      g_report_timing = true;
    } else if (wcscmp(argv[i], L"--child-reader") == 0) {
      g_child_reader = true;
    } else {
      return false;
    }
  }
  return true;
}

} // namespace

int wmain(int argc, wchar_t **argv) {
  bool list = false;
  if (!parse(argc, argv, list) ||
      (g_host_frames != 0) != (g_host_exe != nullptr)) {
    std::printf("usage: garim-camera-probe [--placeholder | --host-frames N "
                "--host-exe <section_host.exe>] [--report-timing] [--frames "
                "N] [--list]\n");
    return 64;
  }
  std::setvbuf(stdout, nullptr, _IONBF, 0);
  CoInit com(COINIT_APARTMENTTHREADED);
  if (!call("CoInitializeEx", com.result())) {
    return 3;
  }
  std::printf("garim-camera-probe: %s process\n", architecture());
  ComPtr<IMoniker> moniker;
  const HRESULT found = find_camera(moniker);
  if (FAILED(found)) {
    return 3;
  }
  if (found == S_FALSE) {
    std::printf("no \"Garim Camera\" device\n");
    return 2;
  }
  if (list) {
    return 0;
  }
  IMoniker *m = moniker.Get();
  if (g_child_reader) {
    return child_reader(m);
  }
  if (g_host_frames != 0) {
    const Outcome host[] = {
        format_passes(m),
        pause_lets_go_pass(m),
        stop_lets_go_pass(m),
        stream_ends_lets_go_pass(m),
        run_after_pause_pass(m),
        stop_in_receive_then_run_pass(m),
        the_host_counts_one_reader_per_running_graph(m),
        the_count_returns_to_zero_after_pause_and_after_stop(m),
        a_killed_readers_record_is_freed(),
        a_graph_at_one_frame_a_second_is_never_freed(m),
        a_host_restarted_while_readers_stream_feeds_them_again(m),
        a_paused_graph_does_not_keep_a_new_host_out(m),
        a_stop_inside_receive_then_run_keeps_the_new_runs_record(m),
    };
    return exit_code(host, _countof(host));
  }
  SinkOptions own_allocator;
  own_allocator.refuse_allocator = true;
  const Outcome outcomes[] = {
      stream_pass("i420", m, {}, 0, false),
      stream_pass("yuy2", m, {}, 1, false),
      stream_pass("nv12", m, {}, 2, false),
      restart_pass(m),
      stream_pass("intelligent-connect", m, {}, -1, true),
      stream_pass("own-allocator", m, own_allocator, -1, false),
      pause_pass(m),
      pause_stop_pass(m),
      null_renderer_pass(m),
      short_sample_pass(m),
      receive_false_pass(m),
      receive_fail_pass(m),
      stop_in_receive_pass(m),
      // Last: it checks that every object of the DLL has been released.
      stop_waits_pass(m),
  };
  return exit_code(outcomes, _countof(outcomes));
}
