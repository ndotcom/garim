// SPDX-License-Identifier: GPL-3.0-or-later

#include "frame_source.h"

#include "convert.h"
#include "module.h"
#include "section_check.h"

#include <aclapi.h>

#include <atomic>
#include <cstddef>
#include <cwchar>

namespace garim {

namespace {

uint64_t qpc_now(void *) noexcept {
  LARGE_INTEGER now;
  QueryPerformanceCounter(&now);
  return static_cast<uint64_t>(now.QuadPart);
}

uint64_t qpc_frequency() noexcept {
  LARGE_INTEGER frequency;
  QueryPerformanceFrequency(&frequency);
  return static_cast<uint64_t>(frequency.QuadPart);
}

HANDLE open_readers(const wchar_t *name, DWORD *error) noexcept {
  HANDLE table = OpenFileMappingW(kReadersAccess, FALSE, name);
  *error = table != nullptr ? ERROR_SUCCESS : GetLastError();
  return table;
}

// A part of every token, so two claims of one reader in one counter tick
// differ.
std::atomic<uint32_t> g_token_counter{0};

// A token for a claim (RecordHooks; the context is unused).
uint32_t new_token(void *) noexcept {
  LARGE_INTEGER now;
  QueryPerformanceCounter(&now);
  return mix_token(static_cast<uint64_t>(now.QuadPart), GetCurrentProcessId(),
                   GetCurrentThreadId(),
                   g_token_counter.fetch_add(1, std::memory_order_relaxed));
}

// A name it cannot keep whole stays empty and opens nothing: a truncated
// name could be another object's.
void copy_name(wchar_t (&to)[128], const wchar_t *name) noexcept {
  if (name != nullptr && wcslen(name) < _countof(to)) {
    wcscpy_s(to, name);
  }
}

const uint8_t *map_for_reading(HANDLE section) noexcept {
  return static_cast<const uint8_t *>(
      MapViewOfFile(section, FILE_MAP_READ, 0, 0,
                    static_cast<SIZE_T>(GARIM_FRAMES_SECTION_SIZE)));
}

// Memory the system allocated with LocalAlloc, freed on destruction.
struct LocalMemory {
  PSECURITY_DESCRIPTOR descriptor = nullptr;
  LocalMemory() noexcept = default;
  LocalMemory(const LocalMemory &) = delete;
  LocalMemory &operator=(const LocalMemory &) = delete;
  ~LocalMemory() {
    if (descriptor != nullptr) {
      LocalFree(descriptor);
    }
  }
};

// The SID is read only inside the entry: its fixed part (eight bytes)
// before IsValidSid looks at it, its whole length after. Without the first
// check the answer is the same (the second refuses) but IsValidSid reads
// past the entry; no test can see that read, so review keeps it.
bool is_medium_or_higher_label(const ACE_HEADER *ace) noexcept {
  constexpr size_t kSidAt = offsetof(SYSTEM_MANDATORY_LABEL_ACE, SidStart);
  if (ace->AceSize < kSidAt + 8) {
    return false;
  }
  const auto *label = reinterpret_cast<const SYSTEM_MANDATORY_LABEL_ACE *>(ace);
  PSID sid = const_cast<DWORD *>(&label->SidStart);
  const SID_IDENTIFIER_AUTHORITY mandatory = SECURITY_MANDATORY_LABEL_AUTHORITY;
  if (!IsValidSid(sid) || GetLengthSid(sid) > ace->AceSize - kSidAt ||
      memcmp(GetSidIdentifierAuthority(sid), &mandatory, sizeof(mandatory)) !=
          0 ||
      *GetSidSubAuthorityCount(sid) != 1) {
    return false;
  }
  return *GetSidSubAuthority(sid, 0) >= SECURITY_MANDATORY_MEDIUM_RID;
}

// The effective token's user (the thread's when it impersonates, else the
// process's), as the host takes it, copied into `sid`.
bool effective_user(BYTE (&sid)[SECURITY_MAX_SID_SIZE]) noexcept {
  HANDLE raw = nullptr;
  if (!OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, TRUE, &raw)) {
    if (GetLastError() != ERROR_NO_TOKEN ||
        !OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &raw)) {
      return false;
    }
  }
  UniqueHandle token(raw);
  alignas(void *) BYTE buffer[sizeof(TOKEN_USER) + SECURITY_MAX_SID_SIZE];
  DWORD needed = 0;
  if (!GetTokenInformation(token.get(), TokenUser, buffer, sizeof(buffer),
                           &needed)) {
    return false;
  }
  const auto *user = reinterpret_cast<const TOKEN_USER *>(buffer);
  return CopySid(sizeof(sid), sid, user->User.Sid) != FALSE;
}

} // namespace

bool section_is_trusted(PSID owner, const ACL *sacl, PSID user) noexcept {
  if (owner == nullptr || user == nullptr || !IsValidSid(owner) ||
      !IsValidSid(user) || !EqualSid(owner, user) || sacl == nullptr) {
    return false;
  }
  // The first label entry that applies to the object itself decides, as
  // the system's integrity check takes one label per object.
  for (DWORD i = 0; i < sacl->AceCount; ++i) {
    void *entry = nullptr;
    if (!GetAce(const_cast<ACL *>(sacl), i, &entry)) {
      return false;
    }
    const auto *ace = static_cast<const ACE_HEADER *>(entry);
    if (ace->AceType != SYSTEM_MANDATORY_LABEL_ACE_TYPE ||
        (ace->AceFlags & INHERIT_ONLY_ACE) != 0) {
      continue;
    }
    return (ace->AceFlags & INHERITED_ACE) == 0 &&
           is_medium_or_higher_label(ace);
  }
  return false;
}

FrameSource::FrameSource(const wchar_t *frames, const wchar_t *readers,
                         const wchar_t *wake) noexcept
    : FrameSource(frames, readers, wake,
                  Clock{qpc_now, nullptr, qpc_frequency()}, nullptr, nullptr) {}

FrameSource::FrameSource(const wchar_t *name) noexcept
    : FrameSource(name, nullptr, nullptr,
                  Clock{qpc_now, nullptr, qpc_frequency()}, nullptr, nullptr) {}

FrameSource::FrameSource(const wchar_t *name, const Clock &clock,
                         MapView map) noexcept
    : FrameSource(name, nullptr, nullptr, clock, map, nullptr) {}

FrameSource::FrameSource(const wchar_t *frames, const wchar_t *readers,
                         const wchar_t *wake, const Clock &clock, MapView map,
                         OpenTable open_table,
                         const std::atomic<uint64_t> *under_way) noexcept
    : clock_(clock), map_(map != nullptr ? map : map_for_reading),
      open_table_(open_table != nullptr ? open_table : open_readers),
      allowance_ticks_(ms_to_ticks(clock.frequency, kStartAllowanceMs)),
      timeout_ticks_(ms_to_ticks(clock.frequency, GARIM_HOST_BEAT_TIMEOUT_MS)),
      period_ticks_(ms_to_ticks(clock.frequency, GARIM_HOST_BEAT_PERIOD_MS)),
      under_way_(under_way != nullptr ? under_way : &g_start_under_way) {
  copy_name(name_, frames);
  copy_name(readers_name_, readers);
  copy_name(wake_name_, wake);
}

FrameSource::~FrameSource() {
  close_locked();
  release_record_locked();
}

// The word is loaded before the tick's clock is read, so a stamp written
// by another filter in between reads as later than `now`, which counts. A
// tick while suspended (a thread that left GetBuffer after a Pause still
// fills its sample) belongs to no run: it reads a scratch copy of the wait
// state, changes nothing, and delivers the neutral frame whatever kind it
// reports, never the picture, since a paused renderer may keep that sample
// as its still frame. There is no generation guard: an older generation's
// thread stopped inside GetBuffer reads the same host and can at worst mark
// the new run served or give it a sign a moment early, use up the new run's
// proof, or have its tick withheld; each follows the new run's state.
//
// A proof is never kept for a served run: it is dropped before the tick
// and again after it (a host frame, a lap or a "starting" header serves
// the run). The withheld tick (frame_reader.h, `withheld`) returns Nothing
// with the neutral frame in `dst`, never for a run the host has served, so
// a host frame still stays on screen at most the freshness limit plus one
// tick (ADR-0021, "Consistency"); the suspended path is never withheld.
// Every other path ends at the one place the picture is drawn: over the
// neutral frame, on a tick whose final kind is NotRunning (ADR-0012 rule 1).
Delivered FrameSource::fill(Format format, uint8_t *dst,
                            ReaderState &state) noexcept {
  const uint64_t under_way = under_way_->load();
  ExclusiveLock lock(lock_);
  if (suspended_) {
    WaitState scratch = wait_;
    fill_neutral(format, dst);
    return absent_tick(scratch, under_way, clock_, allowance_ticks_,
                       timeout_ticks_, false);
  }
  if (served_) {
    wait_.proof = false;
  }
  Delivered kind = Delivered::NotRunning;
  bool stopping = false;
  const Opened opened = view_ != nullptr ? Opened::Yes : open_locked();
  if (opened != Opened::Yes) {
    fill_neutral(format, dst);
    kind = absent_tick(wait_, under_way, clock_, allowance_ticks_,
                       timeout_ticks_, opened == Opened::NoSection);
  } else {
    const TickResult result =
        read_tick(view_, format, dst, state, wait_, under_way, clock_,
                  allowance_ticks_, timeout_ticks_);
    served_ = served_ || result.served;
    if (!result.keep_open) {
      close_locked();
    }
    kind = result.delivered;
    stopping = result.stopping;
  }
  if (served_) {
    wait_.proof = false;
  } else if (withheld(wait_, kind, record_.link == Link::Holding, stopping,
                      clock_.now(clock_.context),
                      limit_ticks(clock_.frequency))) {
    kind = Delivered::Nothing;
  }
  if (kind == Delivered::NotRunning) {
    draw_not_running(format, dst);
  }
  return kind;
}

void FrameSource::begin_run_locked() noexcept {
  ++epoch_;
  wish_ = false;
  decided_ = false;
  served_ = false;
  wait_ = WaitState{};
}

void FrameSource::suspend() noexcept {
  ExclusiveLock lock(lock_);
  suspended_ = true;
  close_locked();
  release_record_locked();
  begin_run_locked();
}

void FrameSource::resume(uint64_t run) noexcept {
  ExclusiveLock lock(lock_);
  suspended_ = false;
  if (run != run_) {
    release_record_locked();
    run_ = run;
    begin_run_locked();
  }
}

void FrameSource::close(uint64_t run) noexcept {
  ExclusiveLock lock(lock_);
  close_locked();
  if (run == run_) {
    release_record_locked();
  }
}

bool FrameSource::take_start_wish(uint64_t run, uint64_t &epoch) noexcept {
  ExclusiveLock lock(lock_);
  if (suspended_ || run != run_ || decided_ || served_ || !wish_) {
    return false;
  }
  wish_ = false;
  epoch = epoch_;
  return true;
}

void FrameSource::settle_start(uint64_t epoch, StepOutcome outcome,
                               uint64_t stamp) noexcept {
  ExclusiveLock lock(lock_);
  if (epoch != epoch_ || outcome == StepOutcome::NotYet) {
    return;
  }
  decided_ = true;
  if (outcome == StepOutcome::Submitted) {
    begin_own_start(wait_, stamp);
  }
}

// From closed or let go the two objects are opened at most once a beat
// period: a host beats no faster, so nothing new could be seen sooner, and
// a reader of a dead host costs at most four failed opens a second. The
// first beat of a run, and the first after Pause and Run, opens at once.
//
// Every beat of the current run is a step of its wait state (a gap is
// judged here), before the name check and before an open that is paced or
// refused, so a reader with no table or one refused it sees a gap too.
void FrameSource::beat(uint64_t run) noexcept {
  ExclusiveLock lock(lock_);
  if (suspended_ || run != run_) {
    return;
  }
  const uint64_t now = clock_.now(clock_.context);
  note_step(wait_, now, timeout_ticks_);
  if (readers_name_[0] == L'\0') {
    return;
  }
  if (record_.link != Link::Holding) {
    if (now < record_.next_try) {
      return;
    }
    const DWORD error = open_table_locked();
    if (error != ERROR_SUCCESS) {
      record_.next_try = now + period_ticks_;
      // Only a name nobody created is absence; a refused table, a name held
      // by another kind of object, or a header of another layout is
      // someone else's.
      if (error == ERROR_FILE_NOT_FOUND && !decided_ && !served_) {
        wish_ = true;
      }
      return;
    }
  }
  if (!wake_) {
    open_wake_locked(now);
  }
  const RecordHooks hooks{new_token, nullptr, this};
  const bool reopened = record_.link == Link::LetGo;
  const StepResult result =
      reopened ? step_reopened(table_, record_, run, now, hooks)
               : step_open(table_, record_, run, now, timeout_ticks_, hooks);
  record_.link = result.link;
  // After the step, so after any token store.
  if (result.set_wake && wake_) {
    SetEvent(wake_.get());
    ++counters_.wake_set;
  }
  note_step_locked(reopened, result, now);
  if (result.link == Link::LetGo) {
    close_table_locked();
    record_.next_try = now + period_ticks_;
  }
}

// What the run's wait state learns from a step (frame_reader.h): its first
// look at a held table (only a step on a table just opened or held is one,
// never a reopen), and a changed beat, which arms a gap whether or not the
// run is served and is a proof when it is not. A let-go changes nothing
// there. A reopen on an unchanged beat raises nothing.
void FrameSource::note_step_locked(bool reopened, const StepResult &result,
                                   uint64_t now) noexcept {
  if (!reopened && result.link == Link::Holding) {
    note_first_look(wait_, now);
  }
  if (result.beat_changed) {
    note_beat_changed(wait_);
    note_proof(wait_, served_);
  }
}

FrameSource::Counters FrameSource::counters() const noexcept {
  ExclusiveLock lock(lock_);
  Counters copy = counters_;
  copy.holding = view_ != nullptr;
  copy.table_held = table_ != nullptr;
  copy.wake_held = static_cast<bool>(wake_);
  copy.counted = record_.counted;
  return copy;
}

// Under the lock. The handle names one object, so what was checked is what
// is mapped: no window between the check and the map. Only a name nobody
// created is NoSection (ERROR_FILE_NOT_FOUND, read before any other call,
// as open_table_locked tells absence apart): a name held by another kind of
// object, one not ours to open, or a section refused or unmappable is not
// absence.
FrameSource::Opened FrameSource::open_locked() noexcept {
  if (name_[0] == L'\0') {
    return Opened::No;
  }
  HANDLE raw = OpenFileMappingW(kFramesAccess, FALSE, name_);
  const DWORD error = raw != nullptr ? ERROR_SUCCESS : GetLastError();
  UniqueHandle section(raw);
  if (!section) {
    return error == ERROR_FILE_NOT_FOUND ? Opened::NoSection : Opened::No;
  }
  if (!trusted_locked(section.get())) {
    ++counters_.refused_trust;
    return Opened::No;
  }
  const uint8_t *view = map_(section.get());
  if (view == nullptr) {
    ++counters_.refused_map;
    return Opened::No;
  }
  if (check_frames_header(view, GARIM_FRAMES_HEADER_SIZE,
                          GARIM_FRAMES_SECTION_SIZE) != HeaderVerdict::Accept) {
    UnmapViewOfFile(view);
    ++counters_.refused_header;
    return Opened::No;
  }
  section_.reset(section.release());
  view_ = view;
  ++counters_.opened;
  return Opened::Yes;
}

void FrameSource::close_locked() noexcept {
  if (view_ != nullptr) {
    UnmapViewOfFile(view_);
    view_ = nullptr;
  }
  section_.reset();
}

// Under the lock: owner and label of the object behind `object`, read from
// the handle, so what was checked is what is used.
bool FrameSource::trusted_locked(HANDLE object) noexcept {
  if (!has_user_) {
    has_user_ = effective_user(user_);
  }
  PSID owner = nullptr;
  PACL sacl = nullptr;
  LocalMemory descriptor;
  return has_user_ &&
         GetSecurityInfo(object, SE_KERNEL_OBJECT,
                         OWNER_SECURITY_INFORMATION |
                             LABEL_SECURITY_INFORMATION,
                         &owner, nullptr, nullptr, &sacl,
                         &descriptor.descriptor) == ERROR_SUCCESS &&
         section_is_trusted(owner, sacl, user_);
}

// Under the lock. Absent, or refused for writing (a reader below medium
// integrity): nothing held, nothing counted. Of the three virtual cameras
// read, none tells an absent mapping from a refused one (akvirtualcamera
// VCamUtils/src/sharedmemory.cpp L342-348 @9cf77ae6 logs and fails; softcam
// src/softcamcore/Misc.cpp L142-144 @fa38d892 and UnityCapture
// Source/shared.inl L133-134 @3ed54c32 test the handle only), as none acts
// on absence; Firefox tells "is not there" from every other failure by
// exactly ERROR_FILE_NOT_FOUND, for a file it loads
// (browser/app/winlauncher/LauncherProcessWin.cpp L152-156 @124a6f50). What
// decides here is the measured behaviour of a named object, pinned by
// an_absent_table_an_event_of_that_name_and_a_refused_table_are_told_apart:
// a name nobody created gives 2, an event of that name 6, a table that may
// only be read 5.
DWORD FrameSource::open_table_locked() noexcept {
  DWORD error = ERROR_SUCCESS;
  UniqueHandle section(open_table_(readers_name_, &error));
  if (!section) {
    return error != ERROR_SUCCESS ? error : ERROR_GEN_FAILURE;
  }
  if (!trusted_locked(section.get())) {
    ++counters_.table_refused;
    return ERROR_ACCESS_DENIED;
  }
  auto *view = static_cast<uint8_t *>(
      MapViewOfFile(section.get(), FILE_MAP_READ | FILE_MAP_WRITE, 0, 0,
                    static_cast<SIZE_T>(GARIM_READERS_SECTION_SIZE)));
  if (view == nullptr || !readers_header_ok(view, GARIM_READERS_SECTION_SIZE)) {
    if (view != nullptr) {
      UnmapViewOfFile(view);
    }
    ++counters_.table_refused;
    return ERROR_ACCESS_DENIED;
  }
  readers_.reset(section.release());
  table_ = view;
  ++counters_.table_opened;
  return ERROR_SUCCESS;
}

// Under the lock. Without Wake the record is still claimed and counted;
// the host finds it at its next scan, and Wake is tried again at most once
// a beat period (a suspend or a new run tries at once).
void FrameSource::open_wake_locked(uint64_t now) noexcept {
  if (wake_name_[0] == L'\0' || now < record_.wake_next_try) {
    return;
  }
  // Set before every try, from the same `now` the table's next_try is later
  // set from, so it is never later than next_try: a reopen always tries Wake.
  record_.wake_next_try = now + period_ticks_;
  UniqueHandle wake(OpenEventW(kWakeAccess, FALSE, wake_name_));
  if (!wake) {
    return;
  }
  if (!trusted_locked(wake.get())) {
    ++counters_.wake_refused;
    return;
  }
  wake_.reset(wake.release());
  ++counters_.wake_opened;
}

void FrameSource::close_table_locked() noexcept {
  if (table_ != nullptr) {
    UnmapViewOfFile(table_);
    table_ = nullptr;
  }
  readers_.reset();
  wake_.reset();
}

void FrameSource::release_record_locked() noexcept {
  if (table_ != nullptr) {
    clear(table_, record_, run_);
  }
  close_table_locked();
  record_ = RecordState{};
}

} // namespace garim
