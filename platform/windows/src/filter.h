// SPDX-License-Identifier: GPL-3.0-or-later
//
// The camera: a live DirectShow source filter with one output pin, written
// against Microsoft's interface documentation rather than the DirectShow base
// classes.
//
// Invariants:
// - The pin has a COM identity of its own (its IUnknown differs from the
//   filter's) but no reference count of its own: AddRef and Release forward
//   to the filter, as CBasePin does, so a pin can never point at a freed
//   filter.
// - Live-source states (Microsoft, "Filter States"): no sample while paused,
//   and GetState answers VFW_S_CANT_CUE then. The streaming thread exists
//   only from the first Run to Stop; a filter that is loaded but not run
//   costs nothing. Pause does not join the thread: the thread checks the
//   state before each GetBuffer and waits on the stop and run events while
//   paused. Stop sets the state, signals the thread, decommits the
//   allocator so a blocked GetBuffer returns, and then joins, holding the
//   filter's lock for all but the join. Called on the streaming thread
//   itself (a sink stopping the filter from inside Receive), Stop does not
//   join: that thread ends after the Receive returns, and holds a reference
//   to the filter and to the DLL until it has left their code.
// - Frames come from the host's section through a FrameSource (ADR-0021),
//   which also keeps the filter's record in the host's readers table. Pause
//   and Stop suspend it (it clears the record, lets go of all three objects
//   and opens nothing until Run), so a paused or stopped filter holds
//   nothing of the host's even while its thread is blocked in GetBuffer or
//   in the renderer's Receive; a streaming run that ends closes it. The
//   streaming thread beats the record on every wake-up: once per frame
//   tick, and on every slice of at most GARIM_HOST_BEAT_PERIOD_MS of its
//   wait for the next tick, so at least every 250 ms plus the time one
//   delivery takes. After the tick's beat it starts the host when the run
//   wants it (host_start.h), never holding a lock across that step.
// - Every method is noexcept; nothing inside can throw (allocation is
//   new (std::nothrow), no STL containers on COM paths).
#pragma once

#include "com_util.h"
#include "frame_reader.h"
#include "frame_source.h"
#include "garim_transport.h"
#include "media_types.h"
#include "module.h"

#include <atomic>
#include <cstdint>

namespace garim {

class Filter final : public IBaseFilter, public IAMFilterMiscFlags {
public:
  // A new filter with one reference, which the caller owns; null when out of
  // memory or when its events cannot be created. It reads the frames
  // section named `frames_name` and keeps its record in the readers table
  // `readers_name`, setting the wake event `wake_name` (tests pass their own;
  // a null name is an empty one, which opens nothing).
  static Filter *create(const wchar_t *frames_name = GARIM_FRAMES_NAME,
                        const wchar_t *readers_name = GARIM_READERS_NAME,
                        const wchar_t *wake_name = GARIM_WAKE_NAME) noexcept;

  // For tests: whether nobody holds the filter's lock at this instant
  // (TryAcquireSRWLockExclusive; an owner's own try fails, it does not
  // deadlock). The one use: a probe allocator asks from inside Decommit
  // whether a stop decommits while holding the lock. Not for use under
  // Application Verifier, whose SRW checks flag an owner's try.
  bool lock_is_free_for_test() const noexcept;

  // IUnknown
  STDMETHODIMP QueryInterface(REFIID iid, void **out) noexcept override;
  STDMETHODIMP_(ULONG) AddRef() noexcept override;
  STDMETHODIMP_(ULONG) Release() noexcept override;

  // IPersist
  STDMETHODIMP GetClassID(CLSID *clsid) noexcept override;

  // IMediaFilter
  STDMETHODIMP Stop() noexcept override;
  STDMETHODIMP Pause() noexcept override;
  STDMETHODIMP Run(REFERENCE_TIME start) noexcept override;
  STDMETHODIMP GetState(DWORD timeout_ms,
                        FILTER_STATE *state) noexcept override;
  STDMETHODIMP SetSyncSource(IReferenceClock *clock) noexcept override;
  STDMETHODIMP GetSyncSource(IReferenceClock **clock) noexcept override;

  // IBaseFilter
  STDMETHODIMP EnumPins(IEnumPins **pins) noexcept override;
  STDMETHODIMP FindPin(LPCWSTR id, IPin **pin) noexcept override;
  STDMETHODIMP QueryFilterInfo(FILTER_INFO *info) noexcept override;
  STDMETHODIMP JoinFilterGraph(IFilterGraph *graph,
                               LPCWSTR name) noexcept override;
  STDMETHODIMP QueryVendorInfo(LPWSTR *vendor) noexcept override;

  // IAMFilterMiscFlags
  STDMETHODIMP_(ULONG) GetMiscFlags() noexcept override;

private:
  class Pin final : public IPin, public IAMStreamConfig, public IKsPropertySet {
  public:
    explicit Pin(Filter &filter) noexcept : filter_(filter) {}

    // IUnknown: identity of its own, count forwarded to the filter.
    STDMETHODIMP QueryInterface(REFIID iid, void **out) noexcept override;
    STDMETHODIMP_(ULONG) AddRef() noexcept override;
    STDMETHODIMP_(ULONG) Release() noexcept override;

    // IPin
    STDMETHODIMP Connect(IPin *receive,
                         const AM_MEDIA_TYPE *type) noexcept override;
    STDMETHODIMP ReceiveConnection(IPin *connector,
                                   const AM_MEDIA_TYPE *type) noexcept override;
    STDMETHODIMP Disconnect() noexcept override;
    STDMETHODIMP ConnectedTo(IPin **pin) noexcept override;
    STDMETHODIMP ConnectionMediaType(AM_MEDIA_TYPE *type) noexcept override;
    STDMETHODIMP QueryPinInfo(PIN_INFO *info) noexcept override;
    STDMETHODIMP QueryDirection(PIN_DIRECTION *direction) noexcept override;
    STDMETHODIMP QueryId(LPWSTR *id) noexcept override;
    STDMETHODIMP QueryAccept(const AM_MEDIA_TYPE *type) noexcept override;
    STDMETHODIMP EnumMediaTypes(IEnumMediaTypes **types) noexcept override;
    STDMETHODIMP QueryInternalConnections(IPin **pins,
                                          ULONG *count) noexcept override;
    STDMETHODIMP EndOfStream() noexcept override;
    STDMETHODIMP BeginFlush() noexcept override;
    STDMETHODIMP EndFlush() noexcept override;
    STDMETHODIMP NewSegment(REFERENCE_TIME start, REFERENCE_TIME stop,
                            double rate) noexcept override;

    // IAMStreamConfig
    STDMETHODIMP SetFormat(AM_MEDIA_TYPE *type) noexcept override;
    STDMETHODIMP GetFormat(AM_MEDIA_TYPE **type) noexcept override;
    STDMETHODIMP GetNumberOfCapabilities(int *count,
                                         int *size) noexcept override;
    STDMETHODIMP GetStreamCaps(int index, AM_MEDIA_TYPE **type,
                               BYTE *caps) noexcept override;

    // IKsPropertySet
    STDMETHODIMP Set(REFGUID set, DWORD id, void *instance, DWORD instance_size,
                     void *data, DWORD data_size) noexcept override;
    STDMETHODIMP Get(REFGUID set, DWORD id, void *instance, DWORD instance_size,
                     void *data, DWORD data_size,
                     DWORD *returned) noexcept override;
    STDMETHODIMP QuerySupported(REFGUID set, DWORD id,
                                DWORD *support) noexcept override;

  private:
    // Offers one type to `receive`. `accepted` says whether the other pin
    // took the type; a failure after that (allocator) is final.
    HRESULT try_connect(IPin *receive, Requested requested,
                        bool &accepted) noexcept;

    Filter &filter_;
  };

  // How the streaming thread leaves the paused state.
  enum class Resume { Running, AfterPause, Stop };

  Filter(const wchar_t *frames_name, const wchar_t *readers_name,
         const wchar_t *wake_name) noexcept;
  ~Filter();
  Filter(const Filter &) = delete;
  Filter &operator=(const Filter &) = delete;

  // format_ and interval_ in one word for QueryAccept: the entry in the low
  // eight bits, the interval above them.
  static constexpr uint64_t pack_stream_type(Format format,
                                             REFERENCE_TIME interval) noexcept {
    return (static_cast<uint64_t>(interval) << 8) |
           static_cast<uint64_t>(format);
  }
  static_assert(static_cast<uint64_t>(kMaxInterval) < (uint64_t{1} << 56),
                "the largest interval fits above the entry's eight bits");

  HRESULT pause_locked() noexcept;
  // True when called on the streaming thread itself, which it then did not
  // join.
  bool stop_streaming() noexcept;
  static DWORD WINAPI thread_main(void *self) noexcept;
  // What the streaming thread copied at its start, plus its own state.
  struct Stream {
    uint64_t generation = 0; // generation_ when the thread started
    Format format = Format::I420;
    long size = 0;
    REFERENCE_TIME interval = kDefaultInterval;
    ComPtr<IMemInputPin> input;
    ComPtr<IMemAllocator> allocator;
    bool first = true;
    REFERENCE_TIME last_start = -1;
    ReaderState reader; // what this run's reads remember
  };
  void stream() noexcept;
  Resume wait_while_paused(uint64_t generation) noexcept;
  bool wait_until(HANDLE timer, int64_t deadline, int64_t frequency,
                  int64_t slice, uint64_t run) noexcept;
  HRESULT deliver(Stream &stream, uint64_t index) noexcept;
  void start_host_if_wanted(uint64_t generation, uint64_t gap_ticks) noexcept;
  void stamp(IMediaSample *sample, Stream &stream) noexcept;
  bool stop_requested() const noexcept;

  // First member, so the module count drops only after everything else of
  // the filter has been torn down.
  ModuleRef module_ref_;
  std::atomic<ULONG> refs_{1};

  // Guards every member below except the events and the streaming thread's
  // next_index_. clock_ and start_time_ are read by the streaming thread
  // under time_lock_ alone; their writers hold both.
  mutable SRWLOCK lock_ = SRWLOCK_INIT;
  // Guards clock_ and start_time_ for the streaming thread: taken after
  // lock_ by the two writers (Run, SetSyncSource) and alone by stamp, so the
  // streaming thread holds none of lock_ while it holds a sample, and a stop
  // that decommits under lock_ cannot wait on it. The base classes keep the
  // stream-time read off the filter lock for the same reason
  // (CBaseFilter::StreamTime). No test can show a stream that took lock_
  // while holding a sample; review keeps it.
  SRWLOCK time_lock_ = SRWLOCK_INIT;
  FILTER_STATE state_ = State_Stopped;
  IFilterGraph *graph_ = nullptr; // not AddRef'd: the graph owns the filter
  wchar_t name_[MAX_FILTER_NAME] = {};
  ComPtr<IReferenceClock> clock_;
  REFERENCE_TIME start_time_ = 0;
  ComPtr<IPin> peer_;
  ComPtr<IMemInputPin> input_;
  ComPtr<IMemAllocator> allocator_;
  Format format_ = Format::I420;
  REFERENCE_TIME interval_ = kDefaultInterval;
  // Not guarded by lock_: read by QueryAccept, which takes no lock (a
  // renderer may ask from inside the allocator's Commit, which runs under
  // lock_). Both are sequentially consistent; not to be relaxed: QueryAccept
  // loads committed_ before stream_type_. stream_type_ changes only while
  // state_ is Stopped, the Filter Graph Manager serialising connection and
  // state changes; a reconnection while a joined stop still waits (state
  // already Stopped, committed_ not yet down) is an older gap of Connect and
  // SetFormat, which check only the state, and is not widened here.
  //
  // Allocator commitments in force: one from just before Commit on a step
  // out of Stopped (also with no allocator) until after the Decommit, and
  // the join where there is one, of the stop that ended it. Above zero,
  // QueryAccept admits only the stream's type.
  std::atomic<int32_t> committed_{0};
  // format_ and interval_ (pack_stream_type), stored wherever they change
  // (try_connect, SetFormat), under lock_. Initialised from the two members
  // above.
  std::atomic<uint64_t> stream_type_{pack_stream_type(format_, interval_)};
  UniqueHandle thread_;
  // Of thread_, set by Run and cleared by Stop (atomic for the assertion in
  // Release, which reads it without the lock).
  std::atomic<DWORD> thread_id_{0};
  // Advanced by every Stop: a streaming thread whose generation is no
  // longer current stops at its next tick.
  uint64_t generation_ = 0;

  // Manual reset; set by Stop and reset by the next Run. Stop normally
  // joins the thread while it is set; a Stop called on the streaming thread
  // does not join, and that thread sees the event (or its stale run
  // generation) once the Receive it is in returns.
  UniqueHandle stop_event_;
  UniqueHandle run_event_; // manual reset; set while Running
  // The frame index; advances on every tick, delivered or skipped, and is
  // never reset, so a restarted stream keeps moving.
  uint64_t next_index_ = 0;

  // The host's frames; locked on its own, after lock_ when both are held.
  FrameSource source_;

  Pin pin_{*this};
};

} // namespace garim
