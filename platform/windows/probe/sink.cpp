// SPDX-License-Identifier: GPL-3.0-or-later

#include "sink.h"

#include "convert.h"
#include "enums.h"

#include <uuids.h>

#include <algorithm>
#include <cstring>
#include <memory>
#include <new>

namespace garim::probe {

namespace {

constexpr wchar_t kInputName[] = L"In";

int64_t qpc_now() noexcept {
  LARGE_INTEGER now;
  QueryPerformanceCounter(&now);
  return now.QuadPart;
}

double ticks_to_ms(int64_t ticks) noexcept {
  LARGE_INTEGER frequency;
  QueryPerformanceFrequency(&frequency);
  return static_cast<double>(ticks) * 1000.0 /
         static_cast<double>(frequency.QuadPart);
}

// A sample whose buffer is `size` bytes followed by a guard region; a source
// that writes past GetSize() changes the guard.
class FaultySample final : public IMediaSample {
public:
  static constexpr size_t kGuard = 4096;
  static constexpr uint8_t kGuardByte = 0xA5;

  explicit FaultySample(long size) noexcept
      : size_(size), bytes_(new(std::nothrow) uint8_t[size + kGuard]) {
    if (bytes_) {
      std::memset(bytes_.get() + size_, kGuardByte, kGuard);
    }
  }
  bool guard_intact() const noexcept {
    for (size_t i = 0; bytes_ && i < kGuard; ++i) {
      if (bytes_[static_cast<size_t>(size_) + i] != kGuardByte) {
        return false;
      }
    }
    return true;
  }

  STDMETHODIMP QueryInterface(REFIID iid, void **out) noexcept override {
    if (out == nullptr) {
      return E_POINTER;
    }
    if (iid == IID_IUnknown || iid == IID_IMediaSample) {
      *out = static_cast<IMediaSample *>(this);
      AddRef();
      return S_OK;
    }
    *out = nullptr;
    return E_NOINTERFACE;
  }
  STDMETHODIMP_(ULONG) AddRef() noexcept override { return ++refs_; }
  STDMETHODIMP_(ULONG) Release() noexcept override {
    const ULONG left = --refs_;
    if (left == 0) {
      delete this;
    }
    return left;
  }
  STDMETHODIMP GetPointer(BYTE **buffer) noexcept override {
    if (buffer == nullptr) {
      return E_POINTER;
    }
    *buffer = bytes_.get();
    return bytes_ ? S_OK : E_OUTOFMEMORY;
  }
  STDMETHODIMP_(long) GetSize() noexcept override { return size_; }
  STDMETHODIMP GetTime(REFERENCE_TIME *, REFERENCE_TIME *) noexcept override {
    return VFW_E_SAMPLE_TIME_NOT_SET;
  }
  STDMETHODIMP SetTime(REFERENCE_TIME *, REFERENCE_TIME *) noexcept override {
    return S_OK;
  }
  STDMETHODIMP IsSyncPoint() noexcept override { return S_FALSE; }
  STDMETHODIMP SetSyncPoint(BOOL) noexcept override { return S_OK; }
  STDMETHODIMP IsPreroll() noexcept override { return S_FALSE; }
  STDMETHODIMP SetPreroll(BOOL) noexcept override { return S_OK; }
  STDMETHODIMP_(long) GetActualDataLength() noexcept override {
    return actual_;
  }
  STDMETHODIMP SetActualDataLength(long length) noexcept override {
    if (length < 0 || length > size_) {
      return VFW_E_BUFFER_OVERFLOW;
    }
    actual_ = length;
    return S_OK;
  }
  STDMETHODIMP GetMediaType(AM_MEDIA_TYPE **type) noexcept override {
    if (type == nullptr) {
      return E_POINTER;
    }
    *type = nullptr;
    return S_FALSE;
  }
  STDMETHODIMP SetMediaType(AM_MEDIA_TYPE *) noexcept override { return S_OK; }
  STDMETHODIMP IsDiscontinuity() noexcept override { return S_FALSE; }
  STDMETHODIMP SetDiscontinuity(BOOL) noexcept override { return S_OK; }
  STDMETHODIMP GetMediaTime(LONGLONG *, LONGLONG *) noexcept override {
    return VFW_E_MEDIA_TIME_NOT_SET;
  }
  STDMETHODIMP SetMediaTime(LONGLONG *, LONGLONG *) noexcept override {
    return S_OK;
  }

private:
  std::atomic<ULONG> refs_{1};
  const long size_;
  long actual_ = 0;
  std::unique_ptr<uint8_t[]> bytes_;
};

// The allocator of AllocatorFault: ShortProperties grants one byte less than
// asked; ShortSamples claims the full size but hands out one FaultySample one
// byte short of it.
class FaultyAllocator final : public IMemAllocator {
public:
  explicit FaultyAllocator(AllocatorFault fault) noexcept : fault_(fault) {}

  FaultReport report() const noexcept {
    FaultReport r;
    r.get_buffer_calls = get_buffer_calls_.load();
    r.guard_intact = !sample_ || sample_->guard_intact();
    return r;
  }

  STDMETHODIMP QueryInterface(REFIID iid, void **out) noexcept override {
    if (out == nullptr) {
      return E_POINTER;
    }
    if (iid == IID_IUnknown || iid == IID_IMemAllocator) {
      *out = static_cast<IMemAllocator *>(this);
      AddRef();
      return S_OK;
    }
    *out = nullptr;
    return E_NOINTERFACE;
  }
  STDMETHODIMP_(ULONG) AddRef() noexcept override { return ++refs_; }
  STDMETHODIMP_(ULONG) Release() noexcept override {
    const ULONG left = --refs_;
    if (left == 0) {
      delete this;
    }
    return left;
  }
  STDMETHODIMP SetProperties(ALLOCATOR_PROPERTIES *request,
                             ALLOCATOR_PROPERTIES *actual) noexcept override {
    if (request == nullptr || actual == nullptr || request->cbBuffer < 1) {
      return E_POINTER;
    }
    properties_ = *request;
    *actual = *request;
    if (fault_ == AllocatorFault::ShortProperties) {
      actual->cbBuffer = request->cbBuffer - 1;
    } else {
      sample_.Attach(new (std::nothrow) FaultySample(request->cbBuffer - 1));
    }
    return S_OK;
  }
  STDMETHODIMP GetProperties(ALLOCATOR_PROPERTIES *props) noexcept override {
    if (props == nullptr) {
      return E_POINTER;
    }
    *props = properties_;
    return S_OK;
  }
  STDMETHODIMP Commit() noexcept override {
    committed_ = true;
    return S_OK;
  }
  STDMETHODIMP Decommit() noexcept override {
    committed_ = false;
    return S_OK;
  }
  STDMETHODIMP GetBuffer(IMediaSample **sample, REFERENCE_TIME *,
                         REFERENCE_TIME *, DWORD) noexcept override {
    if (sample == nullptr) {
      return E_POINTER;
    }
    *sample = nullptr;
    if (!committed_) {
      return VFW_E_NOT_COMMITTED;
    }
    ++get_buffer_calls_;
    if (!sample_) {
      return E_OUTOFMEMORY;
    }
    *sample = sample_.Get();
    (*sample)->AddRef();
    return S_OK;
  }
  STDMETHODIMP ReleaseBuffer(IMediaSample *) noexcept override { return S_OK; }

private:
  const AllocatorFault fault_;
  std::atomic<ULONG> refs_{1};
  ALLOCATOR_PROPERTIES properties_{};
  std::atomic<bool> committed_{false};
  std::atomic<uint64_t> get_buffer_calls_{0};
  ComPtr<FaultySample> sample_;
};

// A memory allocator whose every sample carries a new media type of
// another format than the connection's (SinkOptions::attach_media_type).
class TypingAllocator final : public IMemAllocator {
public:
  TypingAllocator(IMemAllocator *inner, Format connected) noexcept
      : inner_(inner) {
    fill_media_type(connected == Format::YUY2 ? Format::I420 : Format::YUY2,
                    kDefaultInterval, type_, header_);
  }

  STDMETHODIMP QueryInterface(REFIID iid, void **out) noexcept override {
    if (out == nullptr) {
      return E_POINTER;
    }
    if (iid == IID_IUnknown || iid == IID_IMemAllocator) {
      *out = static_cast<IMemAllocator *>(this);
      AddRef();
      return S_OK;
    }
    *out = nullptr;
    return E_NOINTERFACE;
  }
  STDMETHODIMP_(ULONG) AddRef() noexcept override { return ++refs_; }
  STDMETHODIMP_(ULONG) Release() noexcept override {
    const ULONG left = --refs_;
    if (left == 0) {
      delete this;
    }
    return left;
  }
  STDMETHODIMP SetProperties(ALLOCATOR_PROPERTIES *request,
                             ALLOCATOR_PROPERTIES *actual) noexcept override {
    return inner_->SetProperties(request, actual);
  }
  STDMETHODIMP GetProperties(ALLOCATOR_PROPERTIES *props) noexcept override {
    return inner_->GetProperties(props);
  }
  STDMETHODIMP Commit() noexcept override { return inner_->Commit(); }
  STDMETHODIMP Decommit() noexcept override { return inner_->Decommit(); }
  STDMETHODIMP GetBuffer(IMediaSample **sample, REFERENCE_TIME *start,
                         REFERENCE_TIME *end, DWORD flags) noexcept override {
    const HRESULT hr = inner_->GetBuffer(sample, start, end, flags);
    if (SUCCEEDED(hr)) {
      (*sample)->SetMediaType(&type_);
    }
    return hr;
  }
  STDMETHODIMP ReleaseBuffer(IMediaSample *sample) noexcept override {
    return inner_->ReleaseBuffer(sample);
  }

private:
  std::atomic<ULONG> refs_{1};
  ComPtr<IMemAllocator> inner_;
  AM_MEDIA_TYPE type_{};
  VIDEOINFOHEADER header_{};
};

// Asks `pin` about the stream's own type and another format (Answers).
Answers ask(IPin *pin, Format own, REFERENCE_TIME interval) noexcept {
  Answers answers;
  if (pin == nullptr) {
    return answers;
  }
  AM_MEDIA_TYPE type{};
  VIDEOINFOHEADER header{};
  fill_media_type(own, interval, type, header);
  answers.own = pin->QueryAccept(&type);
  fill_media_type(own == Format::YUY2 ? Format::I420 : Format::YUY2, interval,
                  type, header);
  answers.other = pin->QueryAccept(&type);
  return answers;
}

// A memory allocator wrapped so that its Commit and Decommit ask the camera's
// pin as a renderer may (SinkOptions::asking), recording each call apart.
class AskingAllocator final : public IMemAllocator {
public:
  AskingAllocator(IMemAllocator *inner, Format format, REFERENCE_TIME interval,
                  const AskingOptions &options) noexcept
      : inner_(inner), format_(format), interval_(interval), options_(options),
        pin_(options.pin) {}

  void disarm() noexcept { pin_ = nullptr; }
  void report(AskingReport &r) const noexcept {
    SharedLock lock(lock_);
    std::copy_n(report_.commits, AskingReport::kCalls, r.commits);
    std::copy_n(report_.decommits, AskingReport::kCalls, r.decommits);
    r.commit_calls = report_.commit_calls;
    r.decommit_calls = report_.decommit_calls;
  }

  STDMETHODIMP QueryInterface(REFIID iid, void **out) noexcept override {
    if (out == nullptr) {
      return E_POINTER;
    }
    if (iid == IID_IUnknown || iid == IID_IMemAllocator) {
      *out = static_cast<IMemAllocator *>(this);
      AddRef();
      return S_OK;
    }
    *out = nullptr;
    return E_NOINTERFACE;
  }
  STDMETHODIMP_(ULONG) AddRef() noexcept override { return ++refs_; }
  STDMETHODIMP_(ULONG) Release() noexcept override {
    const ULONG left = --refs_;
    if (left == 0) {
      delete this;
    }
    return left;
  }
  STDMETHODIMP SetProperties(ALLOCATOR_PROPERTIES *request,
                             ALLOCATOR_PROPERTIES *actual) noexcept override {
    return inner_->SetProperties(request, actual);
  }
  STDMETHODIMP GetProperties(ALLOCATOR_PROPERTIES *props) noexcept override {
    return inner_->GetProperties(props);
  }
  STDMETHODIMP Commit() noexcept override {
    if (options_.on_commit) {
      record(ask(pin_.load(), format_, interval_), report_.commits,
             report_.commit_calls);
    }
    return options_.fail_commit ? E_FAIL : inner_->Commit();
  }
  STDMETHODIMP Decommit() noexcept override {
    if (options_.in_decommit != nullptr) {
      options_.in_decommit(options_.in_decommit_context);
    }
    if (options_.on_decommit) {
      record(ask(pin_.load(), format_, interval_), report_.decommits,
             report_.decommit_calls);
    }
    return inner_->Decommit();
  }
  STDMETHODIMP GetBuffer(IMediaSample **sample, REFERENCE_TIME *start,
                         REFERENCE_TIME *end, DWORD flags) noexcept override {
    return inner_->GetBuffer(sample, start, end, flags);
  }
  STDMETHODIMP ReleaseBuffer(IMediaSample *sample) noexcept override {
    return inner_->ReleaseBuffer(sample);
  }

private:
  // Disarmed, nothing is asked and nothing recorded.
  void record(const Answers &answers, Answers *calls, size_t &count) noexcept {
    if (answers.own == E_FAIL && answers.other == E_FAIL) {
      return;
    }
    ExclusiveLock lock(lock_);
    if (count < AskingReport::kCalls) {
      calls[count] = answers;
    }
    ++count;
  }

  std::atomic<ULONG> refs_{1};
  ComPtr<IMemAllocator> inner_;
  const Format format_;
  const REFERENCE_TIME interval_;
  const AskingOptions options_;
  std::atomic<IPin *> pin_;
  mutable SRWLOCK lock_ = SRWLOCK_INIT;
  AskingReport report_; // only the allocator's fields are used
};

size_t luma_offset(Format format, int x, int y) noexcept {
  if (format == Format::YUY2) {
    return static_cast<size_t>(y) * kWidth * 2 + static_cast<size_t>(x) * 2;
  }
  return static_cast<size_t>(y) * kWidth + static_cast<size_t>(x);
}

void chroma_at(Format format, const uint8_t *src, int x, int y, uint8_t &cb,
               uint8_t &cr) noexcept {
  const size_t luma = static_cast<size_t>(kWidth) * kHeight;
  const size_t c = static_cast<size_t>(x / 2);
  if (format == Format::YUY2) {
    const size_t pair = static_cast<size_t>(y) * kWidth * 2 + c * 4;
    cb = src[pair + 1];
    cr = src[pair + 3];
  } else if (format == Format::I420) {
    const size_t plane = luma / 4;
    const size_t at = luma + static_cast<size_t>(y / 2) * (kWidth / 2) + c;
    cb = src[at];
    cr = src[at + plane];
  } else {
    const size_t at = luma + static_cast<size_t>(y / 2) * kWidth + 2 * c;
    cb = src[at];
    cr = src[at + 1];
  }
}

bool within_two(uint8_t value, uint8_t expected) noexcept {
  return value + 2 >= expected && value <= expected + 2;
}

enum class Picture { Neutral, NotRunning, Host, Other };

// The neutral frame, or the "not running" picture, when every byte equals
// it; the host's pattern when the field has its colour within 2 at three
// points away from the blocks and every block is black or white within 2.
Picture classify(Format format, const uint8_t *data, const uint8_t *neutral,
                 const uint8_t *not_running, uint16_t &index) noexcept {
  const size_t size = info(format).image_size;
  if (std::memcmp(data, neutral, size) == 0) {
    return Picture::Neutral;
  }
  if (std::memcmp(data, not_running, size) == 0) {
    return Picture::NotRunning;
  }
  const int r = kPatternBgra[2];
  const int g = kPatternBgra[1];
  const int b = kPatternBgra[0];
  const int field[3][2] = {{640, 360}, {100, 600}, {1200, 100}};
  for (const auto &at : field) {
    uint8_t cb = 0;
    uint8_t cr = 0;
    chroma_at(format, data, at[0], at[1], cb, cr);
    if (!within_two(data[luma_offset(format, at[0], at[1])],
                    luma_of(r, g, b)) ||
        !within_two(cb, cb_of(r, g, b)) || !within_two(cr, cr_of(r, g, b))) {
      return Picture::Other;
    }
  }
  index = 0;
  for (int bit = 0; bit < kPatternBits; ++bit) {
    const uint8_t y = data[luma_offset(
        format, bit * kPatternBlock + kPatternBlock / 2, kPatternBlock / 2)];
    if (within_two(y, luma_of(255, 255, 255))) {
      index = static_cast<uint16_t>(index | (0x8000 >> bit));
    } else if (!within_two(y, luma_of(0, 0, 0))) {
      return Picture::Other;
    }
  }
  return Picture::Host;
}

} // namespace

Sink *Sink::create(const SinkOptions &options) noexcept {
  Sink *sink = new (std::nothrow) Sink(options);
  if (sink != nullptr &&
      (!sink->not_paused_ || !sink->held_ || !sink->release_ ||
       !sink->target_ || !sink->neutral_ || !sink->not_running_)) {
    sink->Release();
    return nullptr;
  }
  return sink;
}

Sink::Sink(const SinkOptions &options) noexcept
    : options_(options), asking_pin_(options.asking.pin),
      not_paused_(CreateEventW(nullptr, TRUE, TRUE, nullptr)),
      held_(CreateEventW(nullptr, FALSE, FALSE, nullptr)),
      release_(CreateEventW(nullptr, FALSE, FALSE, nullptr)),
      target_(CreateEventW(nullptr, TRUE, FALSE, nullptr)),
      neutral_(new(std::nothrow) uint8_t[static_cast<size_t>(kPixels) * 2]),
      not_running_(new(std::nothrow)
                       uint8_t[static_cast<size_t>(kPixels) * 2]) {}

// ---------------------------------------------------------------------------
// Counters

SinkStats Sink::stats() const noexcept {
  std::array<int64_t, 4096> sorted;
  size_t count = 0;
  SinkStats copy;
  {
    SharedLock lock(lock_);
    copy = stats_;
    count = interval_count_;
    std::copy_n(intervals_.begin(), count, sorted.begin());
  }
  if (count > 0) {
    std::sort(sorted.begin(), sorted.begin() + static_cast<ptrdiff_t>(count));
    copy.interval_min_ms = ticks_to_ms(sorted[0]);
    copy.interval_max_ms = ticks_to_ms(sorted[count - 1]);
    copy.interval_median_ms = ticks_to_ms(sorted[count / 2]);
  }
  return copy;
}

void Sink::reset_stats() noexcept {
  ExclusiveLock lock(lock_);
  stats_ = {};
  have_previous_ = false;
  have_host_ = false;
  placeholder_after_host_ = false;
  interval_count_ = 0;
}

void Sink::hold_next_receive() noexcept { hold_ = true; }
void Sink::release_hold() noexcept { SetEvent(release_.get()); }

void Sink::set_frame_target(uint64_t frames) noexcept {
  ExclusiveLock lock(lock_);
  frame_target_ = frames;
  ResetEvent(target_.get());
  if (stats_.frames >= frames) {
    SetEvent(target_.get());
  }
}

bool Sink::connected_format(Format &format) const noexcept {
  SharedLock lock(lock_);
  format = format_;
  return connected_;
}

uint64_t Sink::count(IMediaSample *sample) noexcept {
  const int64_t arrival = qpc_now();
  BYTE *data = nullptr;
  const long length = sample->GetActualDataLength();
  const bool have_data =
      SUCCEEDED(sample->GetPointer(&data)) && data != nullptr;
  REFERENCE_TIME start = 0;
  REFERENCE_TIME end = 0;
  const bool timed = SUCCEEDED(sample->GetTime(&start, &end));
  LONGLONG media_start = 0;
  LONGLONG media_end = 0;
  const bool media = sample->GetMediaTime(&media_start, &media_end) == S_OK;

  ExclusiveLock lock(lock_);
  SinkStats &s = stats_;
  ++s.frames;
  if (length != static_cast<long>(info(format_).image_size)) {
    ++s.size_bad;
  }
  if (!have_data || length != static_cast<long>(info(format_).image_size)) {
    ++s.picture_bad;
  } else {
    count_picture(data);
  }
  if (sample->IsDiscontinuity() == S_OK) {
    ++s.discontinuities;
  }
  if (!media) {
    ++s.no_media_time;
  } else {
    if (have_previous_) {
      if (media_start < previous_media_end_) {
        ++s.repeated;
      } else if (media_start == previous_media_end_) {
        ++s.advanced;
      } else {
        ++s.jumped;
        s.skipped_ticks +=
            static_cast<uint64_t>(media_start - previous_media_end_);
      }
    }
    previous_media_end_ = media_end;
  }
  if (!timed) {
    ++s.no_time;
  } else {
    if (start < 0) {
      ++s.negative_time;
    }
    if (have_previous_ && start <= previous_start_) {
      ++s.not_increasing;
    }
    previous_start_ = start;
    REFERENCE_TIME now = 0;
    if (clock_ && SUCCEEDED(clock_->GetTime(&now))) {
      const REFERENCE_TIME lead = start - (now - start_time_);
      s.lead_max = std::max(s.lead_max, lead);
      s.lag_max = std::max(s.lag_max, -lead);
      s.clock_checked = true;
    }
  }
  if (have_previous_ && interval_count_ < intervals_.size()) {
    intervals_[interval_count_++] = arrival - previous_arrival_;
  }
  previous_arrival_ = arrival;
  have_previous_ = true;
  if (frame_target_ != 0 && s.frames >= frame_target_) {
    SetEvent(target_.get());
  }
  return s.frames;
}

// Under lock_.
void Sink::count_picture(const uint8_t *data) noexcept {
  SinkStats &s = stats_;
  uint16_t index = 0;
  switch (classify(format_, data, neutral_.get(), not_running_.get(), index)) {
  case Picture::Neutral:
    ++s.placeholders;
    placeholder_after_host_ = have_host_;
    break;
  case Picture::NotRunning:
    ++s.not_running;
    if (have_host_) {
      ++s.not_running_after_host;
    }
    break;
  case Picture::Host:
    ++s.host_frames;
    if (!have_host_ || index != last_host_index_) {
      ++s.host_indices;
    }
    if (have_host_ && index < last_host_index_) {
      ++s.host_back;
    }
    if (placeholder_after_host_) {
      ++s.placeholder_between;
      placeholder_after_host_ = false;
    }
    have_host_ = true;
    last_host_index_ = index;
    break;
  case Picture::Other:
    ++s.picture_bad;
    break;
  }
}

bool Sink::fails_as_host_frame() noexcept {
  ExclusiveLock lock(lock_);
  if (options_.fail_at_host_frame == 0 || failed_at_host_frame_ ||
      stats_.host_frames < options_.fail_at_host_frame) {
    return false;
  }
  failed_at_host_frame_ = true;
  return true;
}

FaultReport Sink::fault_report() const noexcept {
  SharedLock lock(lock_);
  return faulty_ ? static_cast<FaultyAllocator *>(faulty_.Get())->report()
                 : FaultReport{};
}

void Sink::rearm_stop_in_receive() noexcept {
  stop_returned_ = false;
  stop_called_ = false;
}

AskingReport Sink::asking_report() const noexcept {
  AskingReport r;
  SharedLock lock(lock_);
  if (asking_) {
    static_cast<AskingAllocator *>(asking_.Get())->report(r);
  }
  r.before_stop = before_stop_;
  r.after_stop = after_stop_;
  return r;
}

void Sink::disarm_asking() noexcept {
  asking_pin_ = nullptr;
  SharedLock lock(lock_);
  if (asking_) {
    static_cast<AskingAllocator *>(asking_.Get())->disarm();
  }
}

bool Sink::stopped_in_receive(HRESULT &result) const noexcept {
  result = stop_result_.load();
  return stop_returned_.load();
}

// Asks the pin of SinkOptions::asking about the connection's type and
// another, outside lock_, and keeps the answers in `answers`.
void Sink::record_around_stop(Answers &answers) noexcept {
  Format format = Format::I420;
  REFERENCE_TIME interval = kDefaultInterval;
  {
    SharedLock lock(lock_);
    format = format_;
    interval = interval_;
  }
  const Answers asked = ask(asking_pin_.load(), format, interval);
  ExclusiveLock lock(lock_);
  answers = asked;
}

// ---------------------------------------------------------------------------
// Filter

STDMETHODIMP Sink::QueryInterface(REFIID iid, void **out) noexcept {
  if (out == nullptr) {
    return E_POINTER;
  }
  if (iid == IID_IUnknown || iid == IID_IPersist || iid == IID_IMediaFilter ||
      iid == IID_IBaseFilter) {
    *out = static_cast<IBaseFilter *>(this);
    AddRef();
    return S_OK;
  }
  *out = nullptr;
  return E_NOINTERFACE;
}

STDMETHODIMP_(ULONG) Sink::AddRef() noexcept { return ++refs_; }

STDMETHODIMP_(ULONG) Sink::Release() noexcept {
  const ULONG left = --refs_;
  if (left == 0) {
    delete this;
  }
  return left;
}

STDMETHODIMP Sink::GetClassID(CLSID *clsid) noexcept {
  if (clsid == nullptr) {
    return E_POINTER;
  }
  *clsid = CLSID_NULL;
  return S_OK;
}

STDMETHODIMP Sink::Stop() noexcept {
  ExclusiveLock lock(lock_);
  state_ = State_Stopped;
  SetEvent(not_paused_.get());
  return S_OK;
}

STDMETHODIMP Sink::Pause() noexcept {
  ExclusiveLock lock(lock_);
  state_ = State_Paused;
  ResetEvent(not_paused_.get());
  return S_OK;
}

STDMETHODIMP Sink::Run(REFERENCE_TIME start) noexcept {
  ExclusiveLock lock(lock_);
  state_ = State_Running;
  start_time_ = start;
  SetEvent(not_paused_.get());
  return S_OK;
}

STDMETHODIMP Sink::GetState(DWORD, FILTER_STATE *state) noexcept {
  if (state == nullptr) {
    return E_POINTER;
  }
  SharedLock lock(lock_);
  *state = state_;
  return S_OK;
}

STDMETHODIMP Sink::SetSyncSource(IReferenceClock *clock) noexcept {
  ExclusiveLock lock(lock_);
  clock_ = clock;
  return S_OK;
}

STDMETHODIMP Sink::GetSyncSource(IReferenceClock **clock) noexcept {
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

STDMETHODIMP Sink::EnumPins(IEnumPins **pins) noexcept {
  return new_pin_enumerator(static_cast<IBaseFilter *>(this), &pin_, 0, pins);
}

STDMETHODIMP Sink::FindPin(LPCWSTR id, IPin **pin) noexcept {
  if (pin == nullptr) {
    return E_POINTER;
  }
  if (id == nullptr || wcscmp(id, kInputName) != 0) {
    *pin = nullptr;
    return VFW_E_NOT_FOUND;
  }
  *pin = &pin_;
  pin_.AddRef();
  return S_OK;
}

STDMETHODIMP Sink::QueryFilterInfo(FILTER_INFO *info) noexcept {
  if (info == nullptr) {
    return E_POINTER;
  }
  SharedLock lock(lock_);
  wcscpy_s(info->achName, L"Garim probe sink");
  info->pGraph = graph_;
  if (graph_ != nullptr) {
    graph_->AddRef();
  }
  return S_OK;
}

STDMETHODIMP Sink::JoinFilterGraph(IFilterGraph *graph, LPCWSTR) noexcept {
  ExclusiveLock lock(lock_);
  graph_ = graph;
  return S_OK;
}

STDMETHODIMP Sink::QueryVendorInfo(LPWSTR *) noexcept { return E_NOTIMPL; }

std::optional<Format> Sink::accepts(const AM_MEDIA_TYPE &type) const noexcept {
  if (type.majortype != MEDIATYPE_Video ||
      type.formattype != FORMAT_VideoInfo || type.pbFormat == nullptr ||
      type.cbFormat < sizeof(VIDEOINFOHEADER)) {
    return std::nullopt;
  }
  const auto &header =
      *reinterpret_cast<const VIDEOINFOHEADER *>(type.pbFormat);
  for (const FormatInfo &entry : kFormats) {
    if (type.subtype == entry.subtype &&
        header.bmiHeader.biCompression == entry.fourcc &&
        header.bmiHeader.biWidth == kWidth &&
        header.bmiHeader.biHeight == kHeight &&
        (!options_.accept_only || *options_.accept_only == entry.format)) {
      return entry.format;
    }
  }
  return std::nullopt;
}

void Sink::wait_if_paused() noexcept {
  if (options_.block_while_paused &&
      WaitForSingleObject(not_paused_.get(), 30000) == WAIT_TIMEOUT) {
    ExclusiveLock lock(lock_);
    ++stats_.blocked_timeouts;
  }
}

// ---------------------------------------------------------------------------
// Input pin

STDMETHODIMP Sink::InputPin::QueryInterface(REFIID iid, void **out) noexcept {
  if (out == nullptr) {
    return E_POINTER;
  }
  if (iid == IID_IUnknown || iid == IID_IPin) {
    *out = static_cast<IPin *>(this);
  } else if (iid == IID_IMemInputPin) {
    *out = static_cast<IMemInputPin *>(this);
  } else {
    *out = nullptr;
    return E_NOINTERFACE;
  }
  AddRef();
  return S_OK;
}

STDMETHODIMP_(ULONG) Sink::InputPin::AddRef() noexcept {
  return sink_.AddRef();
}
STDMETHODIMP_(ULONG) Sink::InputPin::Release() noexcept {
  return sink_.Release();
}

STDMETHODIMP Sink::InputPin::Connect(IPin *, const AM_MEDIA_TYPE *) noexcept {
  return E_UNEXPECTED;
}

STDMETHODIMP
Sink::InputPin::ReceiveConnection(IPin *connector,
                                  const AM_MEDIA_TYPE *type) noexcept {
  if (connector == nullptr || type == nullptr) {
    return E_POINTER;
  }
  ExclusiveLock lock(sink_.lock_);
  if (sink_.connected_) {
    return VFW_E_ALREADY_CONNECTED;
  }
  const std::optional<Format> format = sink_.accepts(*type);
  if (!format) {
    return VFW_E_TYPE_NOT_ACCEPTED;
  }
  sink_.peer_ = connector;
  sink_.format_ = *format;
  fill_neutral(*format, sink_.neutral_.get());
  draw_not_running(*format, sink_.not_running_.get());
  sink_.interval_ = reinterpret_cast<const VIDEOINFOHEADER *>(type->pbFormat)
                        ->AvgTimePerFrame;
  sink_.connected_ = true;
  return S_OK;
}

STDMETHODIMP Sink::InputPin::Disconnect() noexcept {
  ComPtr<IPin> peer;
  ComPtr<IMemAllocator> allocator;
  ExclusiveLock lock(sink_.lock_);
  if (!sink_.connected_) {
    return S_FALSE;
  }
  peer.Swap(sink_.peer_);
  allocator.Swap(sink_.allocator_);
  sink_.connected_ = false;
  return S_OK;
}

STDMETHODIMP Sink::InputPin::ConnectedTo(IPin **pin) noexcept {
  if (pin == nullptr) {
    return E_POINTER;
  }
  SharedLock lock(sink_.lock_);
  *pin = sink_.peer_.Get();
  if (*pin == nullptr) {
    return VFW_E_NOT_CONNECTED;
  }
  (*pin)->AddRef();
  return S_OK;
}

STDMETHODIMP Sink::InputPin::ConnectionMediaType(AM_MEDIA_TYPE *type) noexcept {
  if (type == nullptr) {
    return E_POINTER;
  }
  SharedLock lock(sink_.lock_);
  if (!sink_.connected_) {
    return VFW_E_NOT_CONNECTED;
  }
  return copy_media_type(sink_.format_, sink_.interval_, *type);
}

STDMETHODIMP Sink::InputPin::QueryPinInfo(PIN_INFO *info) noexcept {
  if (info == nullptr) {
    return E_POINTER;
  }
  info->pFilter = static_cast<IBaseFilter *>(&sink_);
  info->pFilter->AddRef();
  info->dir = PINDIR_INPUT;
  wcscpy_s(info->achName, kInputName);
  return S_OK;
}

STDMETHODIMP Sink::InputPin::QueryDirection(PIN_DIRECTION *direction) noexcept {
  if (direction == nullptr) {
    return E_POINTER;
  }
  *direction = PINDIR_INPUT;
  return S_OK;
}

STDMETHODIMP Sink::InputPin::QueryId(LPWSTR *id) noexcept {
  if (id == nullptr) {
    return E_POINTER;
  }
  *id = static_cast<LPWSTR>(CoTaskMemAlloc(sizeof(kInputName)));
  if (*id == nullptr) {
    return E_OUTOFMEMORY;
  }
  std::memcpy(*id, kInputName, sizeof(kInputName));
  return S_OK;
}

STDMETHODIMP Sink::InputPin::QueryAccept(const AM_MEDIA_TYPE *type) noexcept {
  if (type == nullptr) {
    return E_POINTER;
  }
  return sink_.accepts(*type) ? S_OK : S_FALSE;
}

STDMETHODIMP Sink::InputPin::EnumMediaTypes(IEnumMediaTypes **) noexcept {
  return E_NOTIMPL;
}

STDMETHODIMP Sink::InputPin::QueryInternalConnections(IPin **,
                                                      ULONG *) noexcept {
  return E_NOTIMPL;
}

STDMETHODIMP Sink::InputPin::EndOfStream() noexcept { return S_OK; }
STDMETHODIMP Sink::InputPin::BeginFlush() noexcept { return S_OK; }
STDMETHODIMP Sink::InputPin::EndFlush() noexcept { return S_OK; }
STDMETHODIMP Sink::InputPin::NewSegment(REFERENCE_TIME, REFERENCE_TIME,
                                        double) noexcept {
  return S_OK;
}

STDMETHODIMP Sink::InputPin::GetAllocator(IMemAllocator **allocator) noexcept {
  if (allocator == nullptr) {
    return E_POINTER;
  }
  *allocator = nullptr;
  if (sink_.options_.refuse_allocator) {
    return VFW_E_NO_ALLOCATOR;
  }
  ExclusiveLock lock(sink_.lock_);
  if (sink_.options_.allocator_fault != AllocatorFault::None) {
    if (!sink_.faulty_) {
      sink_.faulty_.Attach(new (std::nothrow)
                               FaultyAllocator(sink_.options_.allocator_fault));
    }
    if (!sink_.faulty_) {
      return E_OUTOFMEMORY;
    }
    *allocator = sink_.faulty_.Get();
    (*allocator)->AddRef();
    return S_OK;
  }
  if (!sink_.allocator_) {
    ComPtr<IMemAllocator> memory;
    const HRESULT hr =
        CoCreateInstance(CLSID_MemoryAllocator, nullptr, CLSCTX_INPROC_SERVER,
                         IID_PPV_ARGS(&memory));
    if (FAILED(hr)) {
      return hr;
    }
    const AskingOptions &asking = sink_.options_.asking;
    if (asking.on_commit || asking.on_decommit || asking.fail_commit ||
        asking.in_decommit != nullptr) {
      sink_.asking_.Attach(new (std::nothrow) AskingAllocator(
          memory.Get(), sink_.format_, sink_.interval_, asking));
      if (!sink_.asking_) {
        return E_OUTOFMEMORY;
      }
      sink_.allocator_ = sink_.asking_;
    } else if (sink_.options_.attach_media_type) {
      sink_.allocator_.Attach(new (std::nothrow)
                                  TypingAllocator(memory.Get(), sink_.format_));
      if (!sink_.allocator_) {
        return E_OUTOFMEMORY;
      }
    } else {
      sink_.allocator_ = memory;
    }
  }
  *allocator = sink_.allocator_.Get();
  (*allocator)->AddRef();
  return S_OK;
}

STDMETHODIMP Sink::InputPin::NotifyAllocator(IMemAllocator *allocator,
                                             BOOL) noexcept {
  if (allocator == nullptr) {
    return E_POINTER;
  }
  ExclusiveLock lock(sink_.lock_);
  sink_.allocator_ = allocator;
  return S_OK;
}

STDMETHODIMP
Sink::InputPin::GetAllocatorRequirements(ALLOCATOR_PROPERTIES *) noexcept {
  return E_NOTIMPL;
}

STDMETHODIMP Sink::InputPin::Receive(IMediaSample *sample) noexcept {
  if (sample == nullptr) {
    return E_POINTER;
  }
  sink_.wait_if_paused();
  const uint64_t frame = sink_.count(sample);
  IBaseFilter *stop = sink_.options_.stop_in_receive;
  if (stop != nullptr && !sink_.stop_called_.exchange(true)) {
    const bool asking = sink_.options_.asking.around_stop_in_receive;
    if (asking) {
      sink_.record_around_stop(sink_.before_stop_);
    }
    sink_.stop_result_ = stop->Stop();
    if (asking) {
      sink_.record_around_stop(sink_.after_stop_);
    }
    sink_.stop_returned_ = true;
  }
  if (sink_.hold_.exchange(false)) {
    SetEvent(sink_.held_.get());
    WaitForSingleObject(sink_.release_.get(), INFINITE);
  }
  sink_.receive_return_qpc_ = qpc_now();
  if (sink_.fails_as_host_frame()) {
    return E_FAIL;
  }
  if (frame <= sink_.options_.false_until) {
    return S_FALSE;
  }
  return frame == sink_.options_.fail_at ? E_FAIL : S_OK;
}

STDMETHODIMP Sink::InputPin::ReceiveMultiple(IMediaSample **samples, long count,
                                             long *processed) noexcept {
  if (samples == nullptr || processed == nullptr) {
    return E_POINTER;
  }
  *processed = 0;
  for (long i = 0; i < count; ++i) {
    const HRESULT hr = Receive(samples[i]);
    if (hr != S_OK) {
      return hr;
    }
    ++*processed;
  }
  return S_OK;
}

STDMETHODIMP Sink::InputPin::ReceiveCanBlock() noexcept { return S_OK; }

} // namespace garim::probe
