// SPDX-License-Identifier: GPL-3.0-or-later
//
// The probe's graph helpers (probe/main.cpp) and spike part 2's modes
// (probe/spike_modes.cpp). Every mode prints counters, HRESULTs and process
// facts to stdout only; nothing is written, sent or named.
#pragma once

#include "com_util.h"
#include "sink.h"
#include "spike_result.h"

#include <cstdint>

namespace garim::probe {

// One graph: the camera, the sink and their connection.
struct Graph {
  ComPtr<IGraphBuilder> graph;
  ComPtr<IMediaControl> control;
  ComPtr<IBaseFilter> camera;
  ComPtr<IPin> out;
  ComPtr<Sink> sink;
};

const char *architecture();
// Prints a failed call; true when `hr` succeeded.
bool call(const char *what, HRESULT hr);
// Waits up to `ms`, dispatching window messages as an STA must.
bool pump_until(HANDLE event, DWORD ms);
void read_property(IPropertyBag *bag, const wchar_t *name, wchar_t *buffer,
                   size_t size);
// Lists the video input devices and returns the moniker of the one called
// `name`. S_FALSE when it is not among them.
HRESULT find_camera(const wchar_t *name, ComPtr<IMoniker> &camera);
// caps_index < 0: no SetFormat. intelligent: IGraphBuilder::Connect rather
// than ConnectDirect.
HRESULT build_graph(IMoniker *moniker, const SinkOptions &options,
                    int caps_index, bool intelligent, Graph &g);
HRESULT tear_down(Graph &g);
bool wait_frames(Sink *sink, uint64_t frames);

// Spike part 2 (README, "Spike part 2").
void print_facts(const char *label, const spike::Facts &facts);
// --list: every video input device with its DevicePath and the HRESULT of
// BindToObject. 0 when the devices could be enumerated,
// 3 otherwise.
int list_devices();
// --once: one graph, one Run, 30 frames, `hold_ms` more
// while running, Stop. 0 ok, 1 frames missing, 2 not listed, 3 a call failed.
int run_once(const wchar_t *name, DWORD hold_ms);
// --in-job: puts this process into a new job that kills on close. The
// handle is never closed; the process's death closes the job.
bool enter_new_job();
// --watch: reports every garim-spike-stub.exe seen for `seconds`.
int watch_stubs(DWORD seconds);
// --as: runs `command` (verbatim) with a constructed medium- or low-integrity
// token and returns its exit code; 4 when the token or the start failed.
int run_as(bool low, const wchar_t *command);

} // namespace garim::probe
