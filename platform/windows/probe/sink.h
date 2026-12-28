// SPDX-License-Identifier: GPL-3.0-or-later
//
// A minimal renderer for the probe and the unit tests: one input pin that
// accepts the camera's three formats, tells each sample apart as the
// neutral frame, the "Garim is not running" picture (byte for byte what
// convert's draw_not_running writes for the format) or the test host's
// pattern (and then reads its index), and keeps only counters and arrival
// intervals. No frame is stored. Garim's own, because the SDK no longer ships
// qedit.h's sample grabber; WebRTC and Chromium ship their own sinks for the
// same reason.
#pragma once

#include "com_util.h"
#include "media_types.h"

#include <array>
#include <atomic>
#include <cstdint>
#include <memory>
#include <optional>

namespace garim::probe {

// The test host's pattern (crates/garim-vcam/examples/section_host.rs,
// `--pattern`): a field of kPatternBgra, whose Cb and Cr lie far apart, with
// the frame's index (16 bits) as 16 blocks of kPatternBlock pixels square in
// a row at the top left, bit 15 leftmost, black for 0 and white for 1. The
// blocks' edges are even, so 4:2:0 and 4:2:2 keep them, and the index is
// read from luma alone.
inline constexpr uint8_t kPatternBgra[4] = {0xE0, 0x30, 0x20, 0xFF};
inline constexpr int kPatternBlock = 64;
inline constexpr int kPatternBits = 16;

// A broken allocator the sink can hand out, to prove the source never writes
// past a sample.
enum class AllocatorFault {
  None,
  // SetProperties grants one byte less than asked.
  ShortProperties,
  // SetProperties claims to grant what was asked, but every sample is one
  // byte short (GetSize), followed by a guard region that must stay intact.
  ShortSamples,
};

// The camera pin's answers (IPin::QueryAccept) to one asking: for the
// stream's own type (the connection's format and interval) and for another
// format at that interval. E_FAIL: not asked.
struct Answers {
  HRESULT own = E_FAIL;
  HRESULT other = E_FAIL;
};

// The sink asks the camera's pin at the moments a renderer may ask. `pin`
// is not AddRef'd: a counted reference, held by the allocator the camera
// keeps, would keep the camera alive. The caller keeps the pin alive and
// calls Sink::disarm_asking() before it lets the camera go. With any of the
// allocator's options, GetAllocator hands out a memory allocator wrapped in
// one that asks (not combined with refuse_allocator, allocator_fault or
// attach_media_type).
struct AskingOptions {
  IPin *pin = nullptr;
  bool on_commit = false;   // the allocator asks inside Commit
  bool on_decommit = false; // the allocator asks inside Decommit
  bool fail_commit = false; // its Commit answers E_FAIL, committing nothing
  // Receive asks just before the Stop of SinkOptions::stop_in_receive and
  // again after it returned.
  bool around_stop_in_receive = false;
  // Called at the start of the allocator's Decommit, on the thread that
  // decommits, before the inner allocator is asked. Sink::disarm_asking()
  // does not affect it.
  void (*in_decommit)(void *context) = nullptr;
  void *in_decommit_context = nullptr;
};

// What was asked and answered, each call apart (the first kCalls of each).
struct AskingReport {
  static constexpr size_t kCalls = 4;
  Answers commits[kCalls];
  size_t commit_calls = 0;
  Answers decommits[kCalls];
  size_t decommit_calls = 0;
  Answers before_stop;
  Answers after_stop;
};

struct SinkOptions {
  // GetAllocator answers VFW_E_NO_ALLOCATOR, so the source must make its own.
  bool refuse_allocator = false;
  AllocatorFault allocator_fault = AllocatorFault::None;
  // While paused, Receive blocks until Run or Stop, as a renderer does.
  bool block_while_paused = false;
  // Accept only this format (to test the order of negotiation).
  std::optional<Format> accept_only;
  // Receive answers S_FALSE (flushing) for frames 1 to false_until.
  uint64_t false_until = 0;
  // Receive answers E_FAIL once, for frame fail_at (0: never).
  uint64_t fail_at = 0;
  // Receive answers E_FAIL once, for the sample that is the host's pattern
  // frame number fail_at_host_frame (0: never).
  uint64_t fail_at_host_frame = 0;
  // Every sample the sink's allocator hands out carries a new media type
  // (YUY2 when the connection is not, else I420), which the source must
  // ignore: it fills the negotiated format.
  bool attach_media_type = false;
  // The first Receive calls Stop on this filter (not AddRef'd; the caller
  // keeps it alive).
  IBaseFilter *stop_in_receive = nullptr;
  AskingOptions asking;
};

// What the faulty allocator saw (AllocatorFault::ShortSamples).
struct FaultReport {
  uint64_t get_buffer_calls = 0;
  bool guard_intact = true;
};

struct SinkStats {
  uint64_t frames = 0;
  uint64_t size_bad = 0; // GetActualDataLength differs from biSizeImage
  // None of the three: the neutral frame, the "not running" picture, the
  // host's pattern.
  uint64_t picture_bad = 0;
  uint64_t placeholders = 0; // the neutral frame
  uint64_t not_running = 0;  // the "Garim is not running" picture
  // The "not running" picture after a host frame since the last reset.
  uint64_t not_running_after_host = 0;
  uint64_t host_frames = 0;  // the host's pattern
  uint64_t host_indices = 0; // distinct indices among them
  uint64_t host_back = 0;    // an index lower than the one before
  // Neutral frames between two host frames (allowed only before the first
  // and after the last).
  uint64_t placeholder_between = 0;
  // Media times (the filter's tick index) against the previous sample's end.
  uint64_t advanced = 0;
  uint64_t repeated = 0; // the same or an earlier tick
  uint64_t jumped = 0;
  uint64_t skipped_ticks = 0; // gaps in the media times the filter set
  uint64_t no_media_time = 0;
  uint64_t no_time = 0;
  uint64_t negative_time = 0;
  uint64_t not_increasing = 0;
  uint64_t discontinuities = 0;
  uint64_t blocked_timeouts = 0;
  REFERENCE_TIME lead_max = 0; // start time ahead of stream time
  REFERENCE_TIME lag_max = 0;  // start time behind stream time
  bool clock_checked = false;  // lead and lag were measured
  double interval_median_ms = 0;
  double interval_min_ms = 0;
  double interval_max_ms = 0;
};

class Sink final : public IBaseFilter {
public:
  static Sink *create(const SinkOptions &options) noexcept;

  IPin *input() noexcept { return &pin_; }
  SinkStats stats() const noexcept;
  void reset_stats() noexcept;
  // When on, the next Receive signals held_event() and blocks until
  // release_hold(). QPC of the moment that Receive returned is kept.
  void hold_next_receive() noexcept;
  HANDLE held_event() const noexcept { return held_.get(); }
  void release_hold() noexcept;
  int64_t last_receive_return_qpc() const noexcept {
    return receive_return_qpc_.load();
  }
  // Signalled whenever frames() reaches the target set here.
  void set_frame_target(uint64_t frames) noexcept;
  HANDLE target_event() const noexcept { return target_.get(); }
  bool connected_format(Format &format) const noexcept;
  FaultReport fault_report() const noexcept;
  // The result of the Stop called from inside Receive, and whether that call
  // returned (it must not wait for the thread it runs on).
  bool stopped_in_receive(HRESULT &result) const noexcept;
  // The next Receive calls Stop again (SinkOptions::stop_in_receive).
  void rearm_stop_in_receive() noexcept;
  AskingReport asking_report() const noexcept;
  // Nothing asks the pin of SinkOptions::asking from now on.
  void disarm_asking() noexcept;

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

private:
  class InputPin final : public IPin, public IMemInputPin {
  public:
    explicit InputPin(Sink &sink) noexcept : sink_(sink) {}
    STDMETHODIMP QueryInterface(REFIID iid, void **out) noexcept override;
    STDMETHODIMP_(ULONG) AddRef() noexcept override;
    STDMETHODIMP_(ULONG) Release() noexcept override;
    // IPin
    STDMETHODIMP Connect(IPin *, const AM_MEDIA_TYPE *) noexcept override;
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
    STDMETHODIMP NewSegment(REFERENCE_TIME, REFERENCE_TIME,
                            double) noexcept override;
    // IMemInputPin
    STDMETHODIMP GetAllocator(IMemAllocator **allocator) noexcept override;
    STDMETHODIMP NotifyAllocator(IMemAllocator *allocator,
                                 BOOL read_only) noexcept override;
    STDMETHODIMP
    GetAllocatorRequirements(ALLOCATOR_PROPERTIES *props) noexcept override;
    STDMETHODIMP Receive(IMediaSample *sample) noexcept override;
    STDMETHODIMP ReceiveMultiple(IMediaSample **samples, long count,
                                 long *processed) noexcept override;
    STDMETHODIMP ReceiveCanBlock() noexcept override;

  private:
    Sink &sink_;
  };

  explicit Sink(const SinkOptions &options) noexcept;
  ~Sink() = default;
  Sink(const Sink &) = delete;
  Sink &operator=(const Sink &) = delete;

  std::optional<Format> accepts(const AM_MEDIA_TYPE &type) const noexcept;
  // Counts one sample; returns the number of samples so far.
  uint64_t count(IMediaSample *sample) noexcept;
  // Whether this sample is the one fail_at_host_frame names.
  bool fails_as_host_frame() noexcept;
  void count_picture(const uint8_t *data) noexcept;
  void wait_if_paused() noexcept;
  void record_around_stop(Answers &answers) noexcept;

  const SinkOptions options_;
  std::atomic<ULONG> refs_{1};
  mutable SRWLOCK lock_ = SRWLOCK_INIT;
  FILTER_STATE state_ = State_Stopped;
  IFilterGraph *graph_ = nullptr;
  ComPtr<IReferenceClock> clock_;
  REFERENCE_TIME start_time_ = 0;
  ComPtr<IPin> peer_;
  bool connected_ = false;
  Format format_ = Format::I420;
  REFERENCE_TIME interval_ = kDefaultInterval;
  ComPtr<IMemAllocator> allocator_;
  ComPtr<IMemAllocator> faulty_; // the allocator of options_.allocator_fault
  ComPtr<IMemAllocator> asking_; // the allocator of options_.asking
  std::atomic<IPin *> asking_pin_{
      nullptr};         // options_.asking.pin until disarmed
  Answers before_stop_; // guarded by lock_
  Answers after_stop_;  // guarded by lock_

  // Counters, guarded by lock_.
  SinkStats stats_;
  bool have_previous_ = false;
  bool have_host_ = false;
  uint16_t last_host_index_ = 0;
  bool placeholder_after_host_ = false;
  // The neutral frame and the "not running" picture in the connected format
  // (each the size of the largest format), made once at the connection.
  std::unique_ptr<uint8_t[]> neutral_;
  std::unique_ptr<uint8_t[]> not_running_;
  LONGLONG previous_media_end_ = 0;
  REFERENCE_TIME previous_start_ = 0;
  int64_t previous_arrival_ = 0;
  std::array<int64_t, 4096> intervals_{}; // QPC ticks, the first 4096
  size_t interval_count_ = 0;
  uint64_t frame_target_ = 0;

  UniqueHandle not_paused_; // manual reset: set while running or stopped
  UniqueHandle held_;
  UniqueHandle release_;
  std::atomic<bool> hold_{false};
  std::atomic<int64_t> receive_return_qpc_{0};
  UniqueHandle target_;
  std::atomic<bool> stop_called_{false};
  bool failed_at_host_frame_ = false; // guarded by lock_
  std::atomic<bool> stop_returned_{false};
  std::atomic<HRESULT> stop_result_{S_OK};

  InputPin pin_{*this};
};

} // namespace garim::probe
