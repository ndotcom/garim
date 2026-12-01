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
// --placeholder (the default) runs the passes with no host: every sample
// must be the neutral frame. --host-frames N starts the test host
// (`section_host --pattern`, given by --host-exe) for each pass that needs
// one: per format at least N of its frames, then the passes in which the
// filter must let go of the section (the name goes when the host exits)
// and read a new host again. --report-timing prints the checks that depend
// on the machine's scheduling (cadence, intervals, skipped ticks, distance
// from stream time, Stop's duration) without failing on them; content and
// state are judged as always.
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
#include <cwchar>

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
// 0: no host, every sample the neutral frame. Else the host frames wanted
// per format.
uint64_t g_host_frames = 0;
// The test host the probe starts in host mode (section_host.exe).
const wchar_t *g_host_exe = nullptr;
// Report cadence, intervals, skipped ticks and stream-time distance without
// failing on them: the checks that depend on the machine's scheduling.
// CI passes it; on the guest the probe runs without it.
bool g_report_timing = false;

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

HRESULT set_caps(IPin *out, int index) {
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
  hr = config->SetFormat(type.get());
  call("SetFormat", hr);
  return hr;
}

// caps_index < 0: no SetFormat. intelligent: IGraphBuilder::Connect rather
// than ConnectDirect.
HRESULT build_graph(IMoniker *moniker, const SinkOptions &options,
                    int caps_index, bool intelligent, Graph &g) {
  HRESULT hr = CoCreateInstance(CLSID_FilterGraph, nullptr,
                                CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&g.graph));
  if (!call("CoCreateInstance(FilterGraph)", hr) ||
      FAILED(hr = new_camera(moniker, g.camera, g.out))) {
    return hr;
  }
  if (caps_index >= 0 && FAILED(hr = set_caps(g.out.Get(), caps_index))) {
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

// The checks of a streamed pass. `timed`: the graph had a clock, so every
// sample must carry a start time near stream time.
bool judge(const char *name, const SinkStats &s, uint64_t wanted,
           REFERENCE_TIME interval, bool timed) {
  const double interval_ms = static_cast<double>(interval) / 10000.0;
  const char *why = nullptr;
  if (s.frames < wanted) {
    why = "too few frames in time";
  } else if (s.repeated != 0) {
    why = "repeated ticks";
  } else if (s.size_bad + s.picture_bad + s.host_frames != 0) {
    why = "wrong size, or not the neutral frame";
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
              "ticks %llu, picture bad %llu, ts lead max %.1f ms lag max %.1f "
              "ms: %s%s\n",
              name, static_cast<unsigned long long>(s.frames),
              s.interval_median_ms, s.interval_min_ms, s.interval_max_ms,
              static_cast<unsigned long long>(s.advanced),
              static_cast<unsigned long long>(s.repeated),
              static_cast<unsigned long long>(s.jumped),
              static_cast<unsigned long long>(s.skipped_ticks),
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
  const SinkStats stats = g.sink->stats();
  Format format = Format::I420;
  g.sink->connected_format(format);
  if (FAILED(tear_down(g))) {
    return Outcome::ComError;
  }
  std::printf("  (%s negotiated)\n", format == Format::I420   ? "I420"
                                     : format == Format::YUY2 ? "YUY2"
                                                              : "NV12");
  return judge(name, stats, g_frames, kDefaultInterval, true) ? Outcome::Ok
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
      judge("pause", stats, after_pause + 30, kDefaultInterval, true) &&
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
  std::atomic<int64_t> returned{0};
};

DWORD WINAPI call_stop(void *arg) {
  auto *stop = static_cast<StopCall *>(arg);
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
    sink->release_hold();
    const bool joined =
        thread && WaitForSingleObject(thread.get(), 5000) == WAIT_OBJECT_0;
    const bool order =
        joined && stop.returned.load() >= sink->last_receive_return_qpc();
    out->Disconnect();
    sink->input()->Disconnect();
    std::printf("  held %d, Stop still waiting after 300 ms %d, joined %d, "
                "Stop returned after Receive %d\n",
                held, stop_waited, joined, order);
    ok = held && stop_waited && joined && order;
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
                  state == State_Stopped && resumed && stats.repeated == 0 &&
                  timing_ok(stats.jumped == 0) && unload == S_OK;
  std::printf(
      "pass stop-in-receive: Stop 0x%08lx returned, %llu frame, "
      "state %d; after Run %llu frames, repeated %llu, jumped %llu; "
      "everything released, DllCanUnloadNow 0x%08lx after %d ms: %s\n",
      static_cast<unsigned long>(stop),
      static_cast<unsigned long long>(after_stop), static_cast<int>(state),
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

// `section_host --pattern <frames>`, started for one or more passes and
// killed when it goes out of scope (a host that dies without saying
// "stopping"), if it has not exited by then.
class TestHost {
public:
  explicit TestHost(uint64_t frames) {
    wchar_t line[1024];
    swprintf_s(line, L"\"%ls\" --pattern %llu", g_host_exe,
               static_cast<unsigned long long>(frames));
    STARTUPINFOW startup{};
    startup.cb = sizeof(startup);
    PROCESS_INFORMATION info{};
    const HANDLE job = host_job();
    if (job == nullptr ||
        !CreateProcessW(nullptr, line, nullptr, nullptr, FALSE,
                        CREATE_SUSPENDED, nullptr, nullptr, &startup, &info)) {
      std::printf("  call CreateProcess(section_host) failed: %lu\n",
                  GetLastError());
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
  TestHost(const TestHost &) = delete;
  TestHost &operator=(const TestHost &) = delete;
  ~TestHost() {
    if (!process_) {
      return;
    }
    DWORD code = STILL_ACTIVE;
    GetExitCodeProcess(process_.get(), &code);
    if (code == STILL_ACTIVE) {
      TerminateProcess(process_.get(), 1);
      WaitForSingleObject(process_.get(), 10000);
    } else if (code != 0) {
      // Its own line ("section_host: send: ...") went to the console too.
      std::printf("  section_host exited with %lu\n", code);
    }
  }
  bool started() const { return static_cast<bool>(process_); }

private:
  UniqueHandle process_;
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
// nothing that is neither the host's pattern nor the neutral frame. A
// placeholder between two host frames (allowed only before the first and
// after the last) is a timing check, only printed under --report-timing.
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
  } else if (!timing_ok(s.placeholder_between == 0)) {
    why = "a placeholder between host frames";
  }
  std::printf("pass host %s: %llu frames, %llu host frames (%llu indices), "
              "%llu placeholders, %llu between host frames, skipped ticks "
              "%llu, interval median %.1f ms: %s%s\n",
              name, static_cast<unsigned long long>(s.frames),
              static_cast<unsigned long long>(s.host_frames),
              static_cast<unsigned long long>(s.host_indices),
              static_cast<unsigned long long>(s.placeholders),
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

void print_lets_go(const char *name, bool fed, bool gone) {
  std::printf("pass %s: host frames %d, the name went with the host %d: %s\n",
              name, fed, gone, fed && gone ? "ok" : "FAILED");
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
  const bool gone = wait_name_gone();
  if (FAILED(tear_down(g))) {
    return Outcome::ComError;
  }
  print_lets_go("pause-lets-go", fed, gone);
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
  const bool gone = wait_name_gone();
  sink->release_hold();
  const bool joined =
      stopping && WaitForSingleObject(stopping.get(), 10000) == WAIT_OBJECT_0;
  out->Disconnect();
  sink->input()->Disconnect();
  print_lets_go("stop-lets-go", fed && held && joined, gone);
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
  const bool gone = wait_name_gone();
  if (FAILED(tear_down(g))) {
    return Outcome::ComError;
  }
  print_lets_go("stream-ends-lets-go", fed, gone);
  return fed && gone ? Outcome::Ok : Outcome::Failed;
}

// Paused, the filter holds nothing, so its host can go; a new host's frames
// are read after Run.
Outcome run_after_pause_pass(IMoniker *moniker) {
  Graph g;
  bool fed = false;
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
  std::printf("pass run-after-pause-reads-again: fed %d, the name went while "
              "paused %d, a new host read after Run %d: %s\n",
              fed, gone, again, ok ? "ok" : "FAILED");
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
  for (int round = 0; round < 10; ++round) {
    HRESULT stop = E_FAIL;
    const ULONGLONG end = GetTickCount64() + 5000;
    while (!sink->stopped_in_receive(stop) && GetTickCount64() < end) {
      SwitchToThread();
    }
    if (!call("Run", camera->Run(0))) {
      break;
    }
    if (wait_host_frames(sink.Get(), sink->stats().host_frames + 5, 3000)) {
      ++fed;
    }
    sink->rearm_stop_in_receive();
  }
  camera->Stop();
  out->Disconnect();
  sink->input()->Disconnect();
  std::printf("pass stop-in-receive-then-run: host frames after %d of 10 "
              "rounds: %s\n",
              fed, fed == 10 ? "ok" : "FAILED");
  return fed == 10 ? Outcome::Ok : Outcome::Failed;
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
  if (g_host_frames != 0) {
    const Outcome host[] = {
        format_passes(m),        pause_lets_go_pass(m),
        stop_lets_go_pass(m),    stream_ends_lets_go_pass(m),
        run_after_pause_pass(m), stop_in_receive_then_run_pass(m),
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
