// SPDX-License-Identifier: GPL-3.0-or-later
//
// Written from Microsoft's DirectShow documentation (IBaseFilter, IPin,
// IAMStreamConfig, IKsPropertySet, "Filter States", "Live Sources"), except
// two functions adapted from libdshowcapture and marked where they stand:
// Filter::Pin::Get (from OutputPin::Get) and Filter::Pin::QuerySupported
// (from OutputPin::QuerySupported). Which behaviour follows which consumer
// or producer is in platform/windows/README.md.
//
// The adapted functions come from libdshowcapture, source/output-filter.cpp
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
// That is LGPL-2.1-or-later; the full licence text is the COPYING file of
// that repository at that commit (also at
// https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html). The adapted
// functions are listed in THIRD_PARTY.md.

#include "filter.h"

#include "enums.h"
#include "identity.h"

#include <ks.h>
#include <ksmedia.h>
#include <uuids.h>

#include <algorithm>
#include <cassert>
#include <cstring>
#include <new>

namespace garim {

namespace {

// Set on a streaming thread that Stop was called on (from inside Receive):
// that thread holds a reference to the filter, dropped as it leaves.
thread_local bool t_release_filter_on_exit = false;

// Any address inside this module, to find the module's handle.
const char kModuleAnchor = 0;

int64_t qpc_now() noexcept {
  LARGE_INTEGER now;
  QueryPerformanceCounter(&now);
  return now.QuadPart;
}

// The other pin's requirements where it states them, at least three buffers
// (one held downstream, one being drawn, one spare), and its allocator or
// else a CLSID_MemoryAllocator of our own, as CBaseOutputPin::DecideAllocator
// and libdshowcapture do.
HRESULT negotiate_allocator(IPin *receive, long size,
                            ComPtr<IMemInputPin> &input,
                            ComPtr<IMemAllocator> &allocator) noexcept {
  if (FAILED(receive->QueryInterface(IID_PPV_ARGS(&input)))) {
    return VFW_E_NO_TRANSPORT;
  }
  ALLOCATOR_PROPERTIES request{};
  if (FAILED(input->GetAllocatorRequirements(&request))) {
    request = {}; // E_NOTIMPL is common (WebRTC's sink)
  }
  ALLOCATOR_PROPERTIES wanted{};
  wanted.cBuffers = std::max<long>(request.cBuffers, 3);
  wanted.cbBuffer = size;
  wanted.cbAlign = std::max<long>(request.cbAlign, 1);
  wanted.cbPrefix = request.cbPrefix;
  if (FAILED(input->GetAllocator(&allocator))) {
    const HRESULT hr =
        CoCreateInstance(CLSID_MemoryAllocator, nullptr, CLSCTX_INPROC_SERVER,
                         IID_PPV_ARGS(&allocator));
    if (FAILED(hr)) {
      return hr;
    }
  }
  ALLOCATOR_PROPERTIES actual{};
  HRESULT hr = allocator->SetProperties(&wanted, &actual);
  if (SUCCEEDED(hr) && actual.cbBuffer < size) {
    hr = VFW_E_NO_TRANSPORT;
  }
  if (SUCCEEDED(hr)) {
    hr = input->NotifyAllocator(allocator.Get(), FALSE);
  }
  return hr;
}

} // namespace

// ---------------------------------------------------------------------------
// Filter: lifetime and identity

Filter *Filter::create(const wchar_t *frames_name, const wchar_t *readers_name,
                       const wchar_t *wake_name) noexcept {
  Filter *filter =
      new (std::nothrow) Filter(frames_name, readers_name, wake_name);
  if (filter != nullptr && (!filter->stop_event_ || !filter->run_event_)) {
    filter->Release();
    return nullptr;
  }
  return filter;
}

Filter::Filter(const wchar_t *frames_name, const wchar_t *readers_name,
               const wchar_t *wake_name) noexcept
    : stop_event_(CreateEventW(nullptr, TRUE, FALSE, nullptr)),
      run_event_(CreateEventW(nullptr, TRUE, FALSE, nullptr)),
      source_(frames_name, readers_name, wake_name) {}

Filter::~Filter() { stop_streaming(); }

// An exclusive try, the documented one: "If a thread tries to acquire a lock
// that it already holds, that attempt will fail (for
// TryAcquireSRWLockExclusive)" (Microsoft Learn, "Slim Reader/Writer (SRW)
// Locks").
bool Filter::lock_is_free_for_test() const noexcept {
  if (!TryAcquireSRWLockExclusive(&lock_)) {
    return false;
  }
  ReleaseSRWLockExclusive(&lock_);
  return true;
}

STDMETHODIMP Filter::QueryInterface(REFIID iid, void **out) noexcept {
  if (out == nullptr) {
    return E_POINTER;
  }
  if (iid == IID_IUnknown || iid == IID_IPersist || iid == IID_IMediaFilter ||
      iid == IID_IBaseFilter) {
    *out = static_cast<IBaseFilter *>(this);
  } else if (iid == IID_IAMFilterMiscFlags) {
    *out = static_cast<IAMFilterMiscFlags *>(this);
  } else {
    *out = nullptr;
    return E_NOINTERFACE;
  }
  AddRef();
  return S_OK;
}

STDMETHODIMP_(ULONG) Filter::AddRef() noexcept { return ++refs_; }

STDMETHODIMP_(ULONG) Filter::Release() noexcept {
  const ULONG left = --refs_;
  if (left == 0) {
    // The destructor joins the current run's streaming thread, so it must
    // never run on that thread. It may run on an older streaming thread
    // that a Stop called from inside Receive left unjoined (thread_main's
    // last Release): that Stop cleared thread_ and thread_id_, so there is
    // nothing to join and the assertion holds.
    assert(GetCurrentThreadId() != thread_id_.load());
    delete this;
  }
  return left;
}

STDMETHODIMP Filter::GetClassID(CLSID *clsid) noexcept {
  if (clsid == nullptr) {
    return E_POINTER;
  }
  *clsid = kCameraClsid;
  return S_OK;
}

// ---------------------------------------------------------------------------
// Filter: states

STDMETHODIMP Filter::Stop() noexcept {
  if (stop_streaming()) {
    // Stopped from the streaming thread, which nobody joins: it keeps the
    // filter alive until it has left the filter's code (thread_main).
    AddRef();
    t_release_filter_on_exit = true;
  }
  return S_OK;
}

// Under the lock: Stopped -> Paused commits the allocator; Running -> Paused
// only clears the run event, and the thread parks before its next GetBuffer.
// Either way the frames source lets go of the section now, whatever the
// thread is blocked in.
// committed_ counts the step out of Stopped, before Commit so that a
// renderer asking QueryAccept inside Commit gets the strict answer, and only
// that step: Paused -> Paused and Running -> Paused change nothing.
HRESULT Filter::pause_locked() noexcept {
  source_.suspend();
  if (state_ == State_Stopped) {
    ++committed_;
    if (allocator_) {
      const HRESULT hr = allocator_->Commit();
      if (FAILED(hr)) {
        --committed_; // still stopped
        debug_log(L"commit failed: 0x%08lx", static_cast<unsigned long>(hr));
        return hr;
      }
    }
  }
  ResetEvent(run_event_.get());
  state_ = State_Paused;
  return S_OK;
}

STDMETHODIMP Filter::Pause() noexcept {
  ExclusiveLock lock(lock_);
  return pause_locked();
}

STDMETHODIMP Filter::Run(REFERENCE_TIME start) noexcept {
  ExclusiveLock lock(lock_);
  if (state_ == State_Stopped) {
    const HRESULT hr = pause_locked();
    if (FAILED(hr)) {
      return hr;
    }
  }
  // After pause_locked, which suspends the source on the way from Stopped.
  // The run is the generation: Pause then Run keeps it, Stop then Run has
  // advanced it before any new thread exists.
  source_.resume(generation_);
  {
    ExclusiveLock time_lock(time_lock_);
    start_time_ = start;
  }
  state_ = State_Running;
  SetEvent(run_event_.get());
  // A stream that ended by itself (a short sample or a failed Receive) left its
  // thread handle behind; that thread has exited, so it is closed and a new one
  // started.
  if (thread_ && WaitForSingleObject(thread_.get(), 0) == WAIT_OBJECT_0) {
    thread_.reset();
    thread_id_ = 0;
  }
  if (peer_ && !thread_) {
    ResetEvent(stop_event_.get());
    DWORD id = 0;
    thread_.reset(CreateThread(nullptr, 0, thread_main, this, 0, &id));
    thread_id_ = id;
    if (!thread_) {
      const HRESULT hr = HRESULT_FROM_WIN32(GetLastError());
      debug_log(L"no streaming thread: 0x%08lx",
                static_cast<unsigned long>(hr));
      ResetEvent(run_event_.get());
      state_ = State_Paused;
      return hr;
    }
  }
  return S_OK;
}

// Microsoft's order for a source stopping (CSourceStream::Inactive): state
// first, then wake the thread, decommit so a blocked GetBuffer returns, and
// join; all but the join holding the filter's lock. The graph has stopped
// the downstream filters already, so a Receive in progress returns; no
// Receive starts after this returns.
// Called on the streaming thread itself (a sink that stops the filter from
// inside Receive), it cannot join: it returns at once, and the thread ends
// after that Receive returns, since its run is no longer the current one.
// The stop that left a non-stopped state ends the commitment pause_locked
// counted, as its last step.
bool Filter::stop_streaming() noexcept {
  UniqueHandle thread;
  ComPtr<IMemAllocator> allocator;
  bool on_streaming_thread = false;
  bool was_streaming = false;
  {
    ExclusiveLock lock(lock_);
    // Of two racing stops only the first sees a non-stopped state.
    was_streaming = state_ != State_Stopped;
    state_ = State_Stopped;
    ++generation_;
    ResetEvent(run_event_.get());
    thread.reset(thread_.release());
    on_streaming_thread = thread && thread_id_ == GetCurrentThreadId();
    thread_id_ = 0;
    allocator = allocator_;
    // Under lock_, so a Run that follows at once (also after a Stop called
    // from inside Receive) resumes the source after this, never before; and
    // before the join, which may wait for a Receive that blocks. suspend()
    // waits for at most one tick's read, since fill() takes only the
    // source's lock. No test can hit the window this closes if the call
    // were moved after the lock is released (the probe's
    // stop-in-receive-then-run pass exercises the order and passes either
    // way); review keeps it.
    source_.suspend();
    // Still under lock_: a later Pause or Run commits the allocator, and a
    // Run resets the stop event, under the same lock, so both calls here
    // come before it. Outside the lock, a stop made from inside Receive
    // (which nobody joins) could land both on a run started in between,
    // ending its new thread at once or leaving its allocator decommitted, so
    // every tick is skipped (issue #229). The base classes hold the filter
    // lock across the stop too (CBaseFilter::Stop, CSourceStream::Inactive),
    // and Microsoft's "Stopping" says the Stop method holds the filter lock;
    // their lock is a critical section, which a thread may take again, and
    // lock_ is not. So a consumer's Decommit that called back into a method
    // of ours that takes lock_ would deadlock here, as its Commit
    // (pause_locked) always could: QueryAccept takes no lock for that reason.
    // The join stays outside, since the streaming thread takes lock_ shared.
    // connect_test checks that Decommit runs under the lock; the stop
    // event's place here has no test (nothing calls back from SetEvent to
    // ask), and review keeps it.
    SetEvent(stop_event_.get());
    if (allocator) {
      allocator->Decommit();
    }
  }
  if (thread && !on_streaming_thread) {
    WaitForSingleObject(thread.get(), INFINITE);
  }
  // Last, after Decommit and the join: QueryAccept stays strict while a
  // renderer still holds the stream (asked inside Decommit, or from a
  // Receive that the join waits for), as the base classes' CBaseFilter::Stop
  // sets m_State only after its pins' Inactive has decommitted and joined.
  // The probe's stop-waits pass and connect_test's Decommit test show part
  // of this order; a Receive asking while the join waits has no
  // deterministic test, so review keeps the order.
  if (was_streaming) {
    --committed_;
  }
  return on_streaming_thread;
}

STDMETHODIMP Filter::GetState(DWORD, FILTER_STATE *state) noexcept {
  if (state == nullptr) {
    return E_POINTER;
  }
  SharedLock lock(lock_);
  *state = state_;
  // A live source cannot cue data while paused.
  return state_ == State_Paused ? VFW_S_CANT_CUE : S_OK;
}

STDMETHODIMP Filter::SetSyncSource(IReferenceClock *clock) noexcept {
  ExclusiveLock lock(lock_);
  ExclusiveLock time_lock(time_lock_);
  clock_ = clock;
  return S_OK;
}

STDMETHODIMP Filter::GetSyncSource(IReferenceClock **clock) noexcept {
  if (clock == nullptr) {
    return E_POINTER;
  }
  SharedLock lock(lock_);
  *clock = clock_.Get();
  if (*clock != nullptr) {
    (*clock)->AddRef();
  }
  return S_OK;
}

// ---------------------------------------------------------------------------
// Filter: IBaseFilter and IAMFilterMiscFlags

STDMETHODIMP Filter::EnumPins(IEnumPins **pins) noexcept {
  return new_pin_enumerator(static_cast<IBaseFilter *>(this), &pin_, 0, pins);
}

STDMETHODIMP Filter::FindPin(LPCWSTR id, IPin **pin) noexcept {
  if (pin == nullptr) {
    return E_POINTER;
  }
  if (id == nullptr || wcscmp(id, kPinName) != 0) {
    *pin = nullptr;
    return VFW_E_NOT_FOUND;
  }
  *pin = &pin_;
  pin_.AddRef();
  return S_OK;
}

STDMETHODIMP Filter::QueryFilterInfo(FILTER_INFO *info) noexcept {
  if (info == nullptr) {
    return E_POINTER;
  }
  SharedLock lock(lock_);
  wcscpy_s(info->achName, name_);
  info->pGraph = graph_;
  if (graph_ != nullptr) {
    graph_->AddRef();
  }
  return S_OK;
}

STDMETHODIMP Filter::JoinFilterGraph(IFilterGraph *graph,
                                     LPCWSTR name) noexcept {
  ExclusiveLock lock(lock_);
  graph_ = graph;
  name_[0] = L'\0';
  if (name != nullptr) {
    wcsncpy_s(name_, name, _TRUNCATE);
  }
  return S_OK;
}

STDMETHODIMP Filter::QueryVendorInfo(LPWSTR *) noexcept { return E_NOTIMPL; }

STDMETHODIMP_(ULONG) Filter::GetMiscFlags() noexcept {
  return AM_FILTER_MISC_FLAGS_IS_SOURCE;
}

// ---------------------------------------------------------------------------
// Filter: the streaming thread

// The thread holds its own reference to the DLL and drops it with
// FreeLibraryAndExitThread, its last instruction: a thread stopped from
// itself is not joined and may outlive every object of the DLL, so no code
// of the DLL may run after the module count could reach zero.
DWORD WINAPI Filter::thread_main(void *self) noexcept {
  HMODULE module = nullptr;
  GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                     reinterpret_cast<LPCWSTR>(&kModuleAnchor), &module);
  {
    // The thread joins the multithreaded apartment for its whole life, as
    // the DirectShow base classes' streaming threads do (CAMThread::
    // InitialThreadProc, wxutil.cpp), since it calls COM objects of the
    // consumer (allocator, input pin, clock). The scope covers the Release
    // below too: if it is the last one, the filter's destructor releases
    // those objects on this thread, inside the apartment.
    CoInit com(COINIT_MULTITHREADED);
    auto *filter = static_cast<Filter *>(self);
    filter->stream();
    if (t_release_filter_on_exit) {
      t_release_filter_on_exit = false;
      filter->Release();
    }
  }
  if (module != nullptr) {
    FreeLibraryAndExitThread(module, 0);
  }
  return 0;
}

bool Filter::stop_requested() const noexcept {
  return WaitForSingleObject(stop_event_.get(), 0) == WAIT_OBJECT_0;
}

// While paused, waits on {stop, run}; stop is listed first, so it wins when
// both are set. A thread whose run was stopped (its generation is no longer
// the current one) always gets Stop, even if a new Run has begun since:
// after a Stop called on this thread itself, no one joins it, and it must
// not keep streaming beside the next run's thread.
Filter::Resume Filter::wait_while_paused(uint64_t generation) noexcept {
  bool waited = false;
  for (;;) {
    FILTER_STATE state;
    {
      SharedLock lock(lock_);
      state = generation == generation_ ? state_ : State_Stopped;
    }
    if (state == State_Running) {
      return waited ? Resume::AfterPause : Resume::Running;
    }
    if (state == State_Stopped) {
      return Resume::Stop;
    }
    const HANDLE events[] = {stop_event_.get(), run_event_.get()};
    if (WaitForMultipleObjects(2, events, FALSE, INFINITE) !=
        WAIT_OBJECT_0 + 1) {
      return Resume::Stop;
    }
    waited = true;
  }
}

// Waits until `deadline` (QPC ticks) or Stop, in slices of at most `slice`
// (GARIM_HOST_BEAT_PERIOD_MS): every slice but the last beats the readers
// table for `run`, so the record's heartbeat does not depend on the frame
// interval (ADR-0021's amendment of 2026-12-02). The last slice does not
// beat (the frame tick does) and returns when its timer fires, early or
// not: the next deadline is absolute. False on Stop.
bool Filter::wait_until(HANDLE timer, int64_t deadline, int64_t frequency,
                        int64_t slice, uint64_t run) noexcept {
  for (;;) {
    const int64_t now = qpc_now();
    const SliceStep step = next_slice(now, deadline, slice);
    const int64_t due = step.due - now;
    if (due <= 0) {
      return !stop_requested();
    }
    LARGE_INTEGER relative; // negative: relative, in 100 ns units
    relative.QuadPart = -std::max<int64_t>(due * 10000000 / frequency, 1);
    if (!SetWaitableTimer(timer, &relative, 0, nullptr, nullptr, FALSE)) {
      return false;
    }
    const HANDLE events[] = {stop_event_.get(), timer};
    if (WaitForMultipleObjects(2, events, FALSE, INFINITE) !=
        WAIT_OBJECT_0 + 1) {
      return false;
    }
    if (step.last) {
      return true;
    }
    source_.beat(run);
  }
}

// The one place a start of the host is decided (ADR-0021, "Starting the
// host"), after the tick's beat: a beat (also a slice's) only stores the
// wish. Neither lock is held across the step, which reads the token and one
// registry value and queues the start on the thread pool. On NotYet nothing
// is settled: a later beat stores the wish again, and the step's first act
// is the pacing word. A Stop, or a Pause and Run, between the take and the
// settle makes the settle a no-op; a host may then have been started for a
// run that ended, which quits by its own rule.
void Filter::start_host_if_wanted(uint64_t generation,
                                  uint64_t gap_ticks) noexcept {
  uint64_t epoch = 0;
  if (!source_.take_start_wish(generation, epoch)) {
    return;
  }
  uint64_t stamp = 0;
  Refusal reason = Refusal::None;
  const StepOutcome outcome = product_start_step(
      static_cast<uint64_t>(qpc_now()), gap_ticks, stamp, reason);
  source_.settle_start(epoch, outcome, stamp);
}

// Stream time from the graph's clock, so a renderer schedules the sample
// for now: never negative, and strictly increasing within one thread's run.
// Without a clock the sample carries no time.
void Filter::stamp(IMediaSample *sample, Stream &s) noexcept {
  ComPtr<IReferenceClock> clock;
  REFERENCE_TIME base = 0;
  {
    SharedLock lock(time_lock_);
    clock = clock_;
    base = start_time_;
  }
  REFERENCE_TIME now = 0;
  if (!clock || FAILED(clock->GetTime(&now))) {
    sample->SetTime(nullptr, nullptr);
    return;
  }
  REFERENCE_TIME start = std::max<REFERENCE_TIME>(now - base, 0);
  start = std::max(start, s.last_start + 1);
  REFERENCE_TIME end = start + s.interval;
  sample->SetTime(&start, &end);
  s.last_start = start;
}

// S_OK when delivered or when the sink is flushing (S_FALSE from Receive:
// keep delivering, as akvirtualcamera does, rather than stop for good as the
// base classes do, which would freeze the picture). S_FALSE: no buffer this
// tick, or no frame for it (the source read nothing consistent while its
// last frame is still fresh, or withheld the tick while a resting host's
// beat may still prove a start; FrameSource::fill), so the tick is skipped.
// A failure ends the stream; nothing is delivered after that, so the
// consumer may keep showing the last frame it got until it pauses, stops or
// runs the graph again.
//
// A media type the consumer's allocator attached to the sample
// (IMediaSample::GetMediaType) is not acted on: the sample is filled in the
// negotiated format and the attached type is left on it. Microsoft's
// "QueryAccept (Upstream)" lets a renderer with its own allocator propose a
// format that way and asks the upstream filter to deliver in it; none of
// the sources read does, and they split on the type itself: the base
// classes' CSourceStream (softcam, UnityCapture) fill the connection's
// format and leave whatever is attached; akvirtualcamera sets its own type
// on every sample; libdshowcapture (OBS's virtual camera) sets its own only
// when its format changed. Garim follows the base classes, the reference
// most cameras are built on; setting a type on every sample would copy an
// AM_MEDIA_TYPE per tick (their CMediaSample::SetMediaType allocates a copy
// with CreateMediaType). While it streams, QueryAccept admits only the
// stream's own type, so no such proposal is promised. Paths, lines and
// commits are in README.md, "Behaviour".
HRESULT Filter::deliver(Stream &s, uint64_t index) noexcept {
  ComPtr<IMediaSample> sample;
  HRESULT hr = s.allocator->GetBuffer(&sample, nullptr, nullptr, 0);
  if (FAILED(hr)) {
    return stop_requested() ? hr : S_FALSE;
  }
  BYTE *data = nullptr;
  // A sample smaller than the picture ends the stream before anything is
  // written: the buffer belongs to another component of the consumer.
  if (FAILED(sample->GetPointer(&data)) || data == nullptr ||
      sample->GetSize() < s.size) {
    return E_UNEXPECTED;
  }
  // Bytes past the picture in a larger buffer are not part of the sample's
  // data and are left as they are.
  if (source_.fill(s.format, data, s.reader) == Delivered::Nothing) {
    return S_FALSE;
  }
  sample->SetActualDataLength(s.size);
  sample->SetSyncPoint(TRUE);
  sample->SetDiscontinuity(s.first ? TRUE : FALSE);
  LONGLONG media_start = static_cast<LONGLONG>(index);
  LONGLONG media_end = media_start + 1;
  sample->SetMediaTime(&media_start, &media_end);
  stamp(sample.Get(), s);
  s.first = false;
  hr = s.input->Receive(sample.Get());
  return hr == S_FALSE ? S_OK : hr;
}

void Filter::stream() noexcept {
  Stream s;
  {
    SharedLock lock(lock_);
    s.generation = generation_;
    s.format = format_;
    s.interval = interval_;
    s.input = input_;
    s.allocator = allocator_;
  }
  s.size = static_cast<long>(info(s.format).image_size);
  UniqueHandle timer(CreateWaitableTimerExW(
      nullptr, nullptr, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
      TIMER_ALL_ACCESS));
  if (!timer) { // before Windows 10 1803
    timer.reset(CreateWaitableTimerExW(nullptr, nullptr, 0, TIMER_ALL_ACCESS));
  }
  LARGE_INTEGER frequency;
  QueryPerformanceFrequency(&frequency);
  const int64_t period = s.interval * frequency.QuadPart / 10000000;
  const auto slice = static_cast<int64_t>(ms_to_ticks(
      static_cast<uint64_t>(frequency.QuadPart), GARIM_HOST_BEAT_PERIOD_MS));
  const uint64_t gap_ticks =
      ms_to_ticks(static_cast<uint64_t>(frequency.QuadPart), kStartGapMs);
  if (!timer || !s.input || !s.allocator || period <= 0) {
    debug_log(L"stream not started");
    return;
  }
  debug_log(L"stream start: format %d, interval %lld",
            static_cast<int>(s.format), static_cast<long long>(s.interval));
  uint64_t skipped = 0;
  int64_t deadline = qpc_now();
  for (;;) {
    if (!wait_until(timer.get(), deadline, frequency.QuadPart, slice,
                    s.generation)) {
      break;
    }
    const Resume resume = wait_while_paused(s.generation);
    if (resume == Resume::Stop) {
      break;
    }
    // Once per frame tick, before GetBuffer, so the count does not depend
    // on a buffer or a frame, and the first claim of a run comes before
    // its first open of Frames.
    source_.beat(s.generation);
    start_host_if_wanted(s.generation, gap_ticks);
    const int64_t now = qpc_now();
    if (resume == Resume::AfterPause) {
      deadline = now;
    } else if (now - deadline > period) {
      // Late by more than an interval: the next deadline moves to now plus
      // one interval, so there is no burst. The index still advances by the
      // ticks missed, so a skip shows as a jump.
      const int64_t missed = (now - deadline) / period;
      skipped += static_cast<uint64_t>(missed);
      next_index_ += static_cast<uint64_t>(missed);
      deadline = now;
    }
    deadline += period;
    const HRESULT hr = deliver(s, next_index_++);
    if (hr == S_FALSE) {
      ++skipped;
    } else if (FAILED(hr)) {
      debug_log(L"stream ends: 0x%08lx", static_cast<unsigned long>(hr));
      break;
    }
  }
  // Whatever ended the loop, this run lets go of the section, and clears
  // its record if it is still the current run. If a newer run streams
  // already (this thread was stopped from inside Receive), its next tick
  // opens the section again and its record is left alone. A loop ended by
  // the consumer (a short sample, a failed Receive) delivers nothing more:
  // what the consumer shows then is its own last frame, until Pause, Stop
  // or Run.
  source_.close(s.generation);
  debug_log(L"stream stop: %llu ticks skipped",
            static_cast<unsigned long long>(skipped));
}

// ---------------------------------------------------------------------------
// Pin: identity and connection

STDMETHODIMP Filter::Pin::QueryInterface(REFIID iid, void **out) noexcept {
  if (out == nullptr) {
    return E_POINTER;
  }
  if (iid == IID_IUnknown || iid == IID_IPin) {
    *out = static_cast<IPin *>(this);
  } else if (iid == IID_IAMStreamConfig) {
    *out = static_cast<IAMStreamConfig *>(this);
  } else if (iid == IID_IKsPropertySet) {
    *out = static_cast<IKsPropertySet *>(this);
  } else {
    *out = nullptr;
    return E_NOINTERFACE;
  }
  AddRef();
  return S_OK;
}

STDMETHODIMP_(ULONG) Filter::Pin::AddRef() noexcept { return filter_.AddRef(); }

STDMETHODIMP_(ULONG) Filter::Pin::Release() noexcept {
  return filter_.Release();
}

HRESULT Filter::Pin::try_connect(IPin *receive, Requested requested,
                                 bool &accepted) noexcept {
  AM_MEDIA_TYPE type;
  VIDEOINFOHEADER header;
  fill_media_type(requested.format, requested.interval, type, header);
  HRESULT hr = receive->ReceiveConnection(this, &type);
  accepted = hr == S_OK;
  if (!accepted) {
    return FAILED(hr) ? hr : VFW_E_TYPE_NOT_ACCEPTED;
  }
  ComPtr<IMemInputPin> input;
  ComPtr<IMemAllocator> allocator;
  hr = negotiate_allocator(receive,
                           static_cast<long>(info(requested.format).image_size),
                           input, allocator);
  if (FAILED(hr)) {
    receive->Disconnect();
    debug_log(L"allocator refused: 0x%08lx", static_cast<unsigned long>(hr));
    return hr;
  }
  ExclusiveLock lock(filter_.lock_);
  filter_.peer_ = receive;
  filter_.input_ = input;
  filter_.allocator_ = allocator;
  filter_.format_ = requested.format;
  filter_.interval_ = requested.interval;
  filter_.stream_type_ = pack_stream_type(requested.format, requested.interval);
  debug_log(L"connected: format %d, interval %lld",
            static_cast<int>(requested.format),
            static_cast<long long>(requested.interval));
  return S_OK;
}

// A full type is taken as it is or refused. A partial type (a GUID_NULL
// wildcard) or none: the current format first, then the table in order,
// skipping entries a partial type does not admit.
STDMETHODIMP Filter::Pin::Connect(IPin *receive,
                                  const AM_MEDIA_TYPE *type) noexcept {
  if (receive == nullptr) {
    return E_POINTER;
  }
  Requested current{};
  {
    SharedLock lock(filter_.lock_);
    if (filter_.state_ != State_Stopped) {
      return VFW_E_NOT_STOPPED;
    }
    if (filter_.peer_) {
      return VFW_E_ALREADY_CONNECTED;
    }
    current = {filter_.format_, filter_.interval_};
  }
  bool accepted = false;
  if (type != nullptr && type->majortype != GUID_NULL &&
      type->subtype != GUID_NULL && type->formattype != GUID_NULL) {
    const std::optional<Requested> requested = validate_requested(*type);
    if (!requested) {
      return VFW_E_TYPE_NOT_ACCEPTED;
    }
    return try_connect(receive, *requested, accepted);
  }
  Requested candidates[1 + kFormats.size()];
  size_t count = 0;
  candidates[count++] = current;
  for (const FormatInfo &entry : kFormats) {
    if (entry.format != current.format) {
      candidates[count++] = {entry.format, kDefaultInterval};
    }
  }
  for (size_t i = 0; i < count; ++i) {
    if (type != nullptr && !partial_type_admits(*type, candidates[i].format)) {
      continue;
    }
    const HRESULT hr = try_connect(receive, candidates[i], accepted);
    if (accepted) {
      return hr;
    }
  }
  return VFW_E_NO_ACCEPTABLE_TYPES;
}

// Input pins only.
STDMETHODIMP Filter::Pin::ReceiveConnection(IPin *,
                                            const AM_MEDIA_TYPE *) noexcept {
  return E_UNEXPECTED;
}

STDMETHODIMP Filter::Pin::Disconnect() noexcept {
  ComPtr<IPin> peer;
  ComPtr<IMemInputPin> input;
  ComPtr<IMemAllocator> allocator;
  ExclusiveLock lock(filter_.lock_);
  if (filter_.state_ != State_Stopped) {
    return VFW_E_NOT_STOPPED;
  }
  if (!filter_.peer_) {
    return S_FALSE;
  }
  // Swapped out and released after the lock, never under it.
  peer.Swap(filter_.peer_);
  input.Swap(filter_.input_);
  allocator.Swap(filter_.allocator_);
  return S_OK;
}

STDMETHODIMP Filter::Pin::ConnectedTo(IPin **pin) noexcept {
  if (pin == nullptr) {
    return E_POINTER;
  }
  SharedLock lock(filter_.lock_);
  *pin = filter_.peer_.Get();
  if (*pin == nullptr) {
    return VFW_E_NOT_CONNECTED;
  }
  (*pin)->AddRef();
  return S_OK;
}

STDMETHODIMP Filter::Pin::ConnectionMediaType(AM_MEDIA_TYPE *type) noexcept {
  if (type == nullptr) {
    return E_POINTER;
  }
  SharedLock lock(filter_.lock_);
  if (!filter_.peer_) {
    return VFW_E_NOT_CONNECTED;
  }
  return copy_media_type(filter_.format_, filter_.interval_, *type);
}

STDMETHODIMP Filter::Pin::QueryPinInfo(PIN_INFO *info) noexcept {
  if (info == nullptr) {
    return E_POINTER;
  }
  info->pFilter = static_cast<IBaseFilter *>(&filter_);
  info->pFilter->AddRef();
  info->dir = PINDIR_OUTPUT;
  wcscpy_s(info->achName, kPinName);
  return S_OK;
}

STDMETHODIMP Filter::Pin::QueryDirection(PIN_DIRECTION *direction) noexcept {
  if (direction == nullptr) {
    return E_POINTER;
  }
  *direction = PINDIR_OUTPUT;
  return S_OK;
}

STDMETHODIMP Filter::Pin::QueryId(LPWSTR *id) noexcept {
  if (id == nullptr) {
    return E_POINTER;
  }
  *id = static_cast<LPWSTR>(CoTaskMemAlloc(sizeof(kPinName)));
  if (*id == nullptr) {
    return E_OUTOFMEMORY;
  }
  std::memcpy(*id, kPinName, sizeof(kPinName));
  return S_OK;
}

// While an allocator commitment is in force (committed_), only the type of
// the stream that runs: the stream never switches format, and a type a
// renderer attaches to a sample is not read (deliver). While stopped, any
// type of the three formats: the pin can be reconnected with it, which is
// what a pass-through filter does after an S_OK (the base classes'
// CTransInPlaceOutputPin). README.md, "Behaviour", has the sources. No
// lock, no allocation, no call out: a renderer may ask from inside Commit,
// which runs under lock_.
STDMETHODIMP Filter::Pin::QueryAccept(const AM_MEDIA_TYPE *type) noexcept {
  if (type == nullptr) {
    return E_POINTER;
  }
  // The count before the word, both sequentially consistent; not to be
  // relaxed (filter.h, committed_).
  if (filter_.committed_.load() > 0) {
    const uint64_t stream = filter_.stream_type_.load();
    return describes_stream(*type, static_cast<Format>(stream & 0xff),
                            static_cast<REFERENCE_TIME>(stream >> 8))
               ? S_OK
               : S_FALSE;
  }
  return validate_requested(*type) ? S_OK : S_FALSE;
}

STDMETHODIMP Filter::Pin::EnumMediaTypes(IEnumMediaTypes **types) noexcept {
  return new_media_type_enumerator(static_cast<IBaseFilter *>(&filter_), 0,
                                   types);
}

STDMETHODIMP Filter::Pin::QueryInternalConnections(IPin **, ULONG *) noexcept {
  return E_NOTIMPL;
}

STDMETHODIMP Filter::Pin::EndOfStream() noexcept { return E_UNEXPECTED; }
STDMETHODIMP Filter::Pin::BeginFlush() noexcept { return E_UNEXPECTED; }
STDMETHODIMP Filter::Pin::EndFlush() noexcept { return E_UNEXPECTED; }
STDMETHODIMP Filter::Pin::NewSegment(REFERENCE_TIME, REFERENCE_TIME,
                                     double) noexcept {
  return E_UNEXPECTED;
}

// ---------------------------------------------------------------------------
// Pin: IAMStreamConfig

// Microsoft's remarks say a connected pin reconnects with the new format.
// This one refuses instead (VFW_E_ALREADY_CONNECTED) unless the type equals
// the current one: neither consumer read calls SetFormat on a connected pin
// (Chromium calls it before ConnectDirect), and WebRTC's sink answers
// QueryAccept with S_FALSE even for types it supports.
STDMETHODIMP Filter::Pin::SetFormat(AM_MEDIA_TYPE *type) noexcept {
  if (type == nullptr) {
    return E_POINTER;
  }
  ExclusiveLock lock(filter_.lock_);
  if (filter_.state_ != State_Stopped) {
    return VFW_E_NOT_STOPPED;
  }
  const std::optional<Requested> requested = validate_requested(*type);
  if (!requested) {
    debug_log(L"format refused");
    return VFW_E_INVALIDMEDIATYPE;
  }
  if (filter_.peer_) {
    return requested->format == filter_.format_ &&
                   requested->interval == filter_.interval_
               ? S_OK
               : VFW_E_ALREADY_CONNECTED;
  }
  filter_.format_ = requested->format;
  filter_.interval_ = requested->interval;
  filter_.stream_type_ =
      pack_stream_type(requested->format, requested->interval);
  debug_log(L"format set: %d, interval %lld",
            static_cast<int>(requested->format),
            static_cast<long long>(requested->interval));
  return S_OK;
}

STDMETHODIMP Filter::Pin::GetFormat(AM_MEDIA_TYPE **type) noexcept {
  if (type == nullptr) {
    return E_POINTER;
  }
  SharedLock lock(filter_.lock_);
  *type = new_media_type(filter_.format_, filter_.interval_);
  return *type == nullptr ? E_OUTOFMEMORY : S_OK;
}

STDMETHODIMP Filter::Pin::GetNumberOfCapabilities(int *count,
                                                  int *size) noexcept {
  if (count == nullptr || size == nullptr) {
    return E_POINTER;
  }
  *count = static_cast<int>(kFormats.size());
  *size = sizeof(VIDEO_STREAM_CONFIG_CAPS);
  return S_OK;
}

STDMETHODIMP Filter::Pin::GetStreamCaps(int index, AM_MEDIA_TYPE **type,
                                        BYTE *caps) noexcept {
  if (type == nullptr || caps == nullptr) {
    return E_POINTER;
  }
  *type = nullptr;
  if (index < 0) {
    return E_INVALIDARG;
  }
  if (static_cast<size_t>(index) >= kFormats.size()) {
    return S_FALSE;
  }
  const Format format = kFormats[static_cast<size_t>(index)].format;
  *type = new_media_type(format, kDefaultInterval);
  if (*type == nullptr) {
    return E_OUTOFMEMORY;
  }
  VIDEO_STREAM_CONFIG_CAPS filled;
  fill_stream_caps(format, filled);
  std::memcpy(caps, &filled, sizeof(filled));
  return S_OK;
}

// ---------------------------------------------------------------------------
// Pin: IKsPropertySet, the pin category Chromium and WebRTC look for

STDMETHODIMP Filter::Pin::Set(REFGUID, DWORD, void *, DWORD, void *,
                              DWORD) noexcept {
  return E_PROP_SET_UNSUPPORTED;
}

// Adapted from libdshowcapture's OutputPin::Get, Copyright (C) 2023 Lain
// Bailey, LGPL-2.1-or-later: see the notice at the top of this file. Both
// consumers need *returned == 16.
STDMETHODIMP Filter::Pin::Get(REFGUID set, DWORD id, void *, DWORD, void *data,
                              DWORD data_size, DWORD *returned) noexcept {
  if (set != AMPROPSETID_Pin) {
    return E_PROP_SET_UNSUPPORTED;
  }
  if (id != AMPROPERTY_PIN_CATEGORY) {
    return E_PROP_ID_UNSUPPORTED;
  }
  if (data == nullptr && returned == nullptr) {
    return E_POINTER;
  }
  if (returned != nullptr) {
    *returned = sizeof(GUID);
  }
  if (data == nullptr) {
    return S_OK;
  }
  if (data_size < sizeof(GUID)) {
    return E_UNEXPECTED;
  }
  *static_cast<GUID *>(data) = PIN_CATEGORY_CAPTURE;
  return S_OK;
}

// Adapted from libdshowcapture's OutputPin::QuerySupported, Copyright (C)
// 2023 Lain Bailey, LGPL-2.1-or-later: see the notice at the top of this
// file.
STDMETHODIMP Filter::Pin::QuerySupported(REFGUID set, DWORD id,
                                         DWORD *support) noexcept {
  if (set != AMPROPSETID_Pin) {
    return E_PROP_SET_UNSUPPORTED;
  }
  if (id != AMPROPERTY_PIN_CATEGORY) {
    return E_PROP_ID_UNSUPPORTED;
  }
  if (support != nullptr) {
    *support = KSPROPERTY_SUPPORT_GET;
  }
  return S_OK;
}

} // namespace garim
