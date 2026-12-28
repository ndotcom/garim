// SPDX-License-Identifier: GPL-3.0-or-later
//
// The filter's hold on the host's objects (ADR-0021): the frames section,
// read only, and the readers table and the wake event, in which it keeps
// its record. Each is opened by name and trusted only when its owner is the
// user the filter runs as (compared by value) and it carries a mandatory
// label of medium or higher; the sections are mapped and their headers
// checked. It creates nothing and never writes the frames section.
//
// Frames: it keeps the view between ticks while the frames are fresh and
// lets go when a tick finds nothing fresh, when the filter pauses or stops
// (suspend), and when a streaming run ends (close). While closed it opens
// again on every tick, without a throttle, as OBS's filter does
// (plugins/win-dshow/virtualcam-module/virtualcam-filter.cpp L216-218 at
// 6b65810: `if (!vq) vq = video_queue_open();` per frame) and softcam does
// (DShowSoftcam.cpp L338-348 at fa38d89), so a restarted host is picked up
// at the next tick. A running consumer stuck inside its renderer's Receive
// keeps the view while it is stuck, as ADR-0021 accepts.
//
// Readers and Wake follow the host's beat instead (ADR-0021's amendments of
// 2026-12-02; the two rules are independent, so beat() never touches
// Frames and fill() never the table): beat() claims and counts the record
// (reader_record), sets Wake after every claim and every reopen, lets go
// of both when the beat stood still for more than GARIM_HOST_BEAT_TIMEOUT_MS
// (keeping the record), and from closed or let go opens them at most once
// per GARIM_HOST_BEAT_PERIOD_MS. Pause and Stop (suspend) clear the record
// and close both; a run that ends (close) clears only its own run's
// record. Only the current run counts: a thread of an older run (stopped
// from inside Receive) does nothing to the record.
//
// Starting the host (host_start.h): a beat that finds no readers table
// (ERROR_FILE_NOT_FOUND, nothing else) stores a wish for the current run
// unless the run has decided or been served. take_start_wish takes it once
// and settle_start records what the start step did; the product calls
// neither while the filter does not start the host (host_start.h), so the
// wish is only recorded and cleared with each run; the tests call both.
// Which placeholder a tick shows follows the run's wait state
// (frame_reader.h): its latest sign that a host may feed soon and the
// process's "start under way" word. beat() hands the wait state each step
// (a gap is judged there), the run's first look at a table and a changed
// beat; fill() hands it the tick's own signs and draws the "Garim is not
// running" picture over the neutral frame on a delivered NotRunning tick of
// a running graph, never while paused. A tick of a run not yet served may
// be withheld at the run's first look at the table. A run is counted apart
// from the generation, which survives a Pause and Run.
//
// One lock guards the handles, the views, the record and the suspended
// flag. A tick holds it for at most one open and one conversion (page-ins
// included; a NotRunning tick's neutral frame and the picture's region,
// which converts about an eighth of a host frame's pixels, are less), a
// beat for at most the two opens of the table and the event
// (open, the owner and label read, a 288-byte map, close); neither holds it
// across GetBuffer or Receive, so Pause and Stop wait at most that long.
// beat() never takes the filter's own lock and is never called with it
// held. The source is used by a run's streaming thread and, briefly, by an
// older thread stopped from inside Receive; the lock covers both.
#pragma once

#include "com_util.h"
#include "frame_reader.h"
#include "garim_transport.h"
#include "host_start.h"
#include "media_types.h"
#include "reader_record.h"

#include <windows.h>

#include <atomic>
#include <cstdint>

namespace garim {

// The access the filter opens the section with: map for reading, and read
// the owner and label. Nothing that writes.
inline constexpr DWORD kFramesAccess = FILE_MAP_READ | READ_CONTROL;

// The readers table: map for reading and writing (the record), and read the
// owner and label. The host grants the user 0x00020007 (garim-vcam
// objects.rs, readers_sddl).
inline constexpr DWORD kReadersAccess =
    FILE_MAP_READ | FILE_MAP_WRITE | READ_CONTROL;

// The wake event: set it, and read the owner and label. The host grants the
// user 0x00020002 (objects.rs, wake_sddl).
inline constexpr DWORD kWakeAccess = EVENT_MODIFY_STATE | READ_CONTROL;

// The start-up allowance of ADR-0012 rule 1: how long a streaming run shows
// the neutral frame after its latest sign that a host may feed soon (or the
// word's stamp; frame_reader.h) before the "Garim is not running" picture.
// 10 s is the macOS camera extension's measured start-up allowance (ADR-0012
// rule 1); Windows' own start-up time is not yet measured against it.
inline constexpr uint64_t kStartAllowanceMs = 10000;

// One start per pacing gap means a stamp in the process's word is never
// replaced inside its allowance; the placeholder's rules (frame_reader) lean
// on it.
static_assert(kStartGapMs >= kStartAllowanceMs);

// Whether a section whose descriptor names `owner` and `sacl` may be read
// by `user`: the owner equals the user by value (EqualSid), and the first
// mandatory-label entry that applies to the object (not inherit-only) is
// explicit, set on the object itself and not inherited (no INHERITED_ACE;
// the host writes `(ML;;NW;;;ME)` with no flags, ADR-0021), lies whole
// inside the SACL, and names a SID of the mandatory-label authority with
// one subauthority of medium or higher. No such entry is a refusal: Garim's
// host always writes the label, so only a stranger's object lacks it.
bool section_is_trusted(PSID owner, const ACL *sacl, PSID user) noexcept;

class FrameSource {
public:
  // Maps the section for reading; null on failure. Tests replace it.
  using MapView = const uint8_t *(*)(HANDLE section);
  // Opens the readers table named `name` with kReadersAccess; null on
  // failure with the system's error in *error (ERROR_FILE_NOT_FOUND: there
  // is no table). Tests replace it to refuse the open as a reader below
  // medium integrity is refused.
  using OpenTable = HANDLE (*)(const wchar_t *name, DWORD *error);

  struct Counters {
    uint64_t opened = 0;         // views mapped and accepted
    uint64_t refused_trust = 0;  // owner, label, or the check itself failed
    uint64_t refused_map = 0;    // the view could not be mapped
    uint64_t refused_header = 0; // the header is not this layout
    bool holding = false;        // a view is held now
    uint64_t table_opened = 0;   // Readers opened, trusted, mapped, accepted
    uint64_t table_refused = 0;  // Readers opened but refused or unmappable
    uint64_t wake_opened = 0;    // Wake opened and trusted
    uint64_t wake_refused = 0;   // Wake opened but not trusted
    uint64_t wake_set = 0;       // SetEvent calls on Wake
    bool table_held = false;     // Readers is held now
    bool wake_held = false;      // Wake is held now
    bool counted = false;        // the record is claimed now
  };

  // The product's: QueryPerformanceCounter, MapViewOfFile. Names are
  // copied; a null name or one longer than 127 characters opens nothing.
  // The filter passes the three generated names.
  FrameSource(const wchar_t *frames, const wchar_t *readers,
              const wchar_t *wake) noexcept;
  // Frames alone: Readers and Wake are never opened (tests pass their own
  // name).
  explicit FrameSource(const wchar_t *name = GARIM_FRAMES_NAME) noexcept;
  // Tests' clock, and map (null: the product's); Frames alone.
  FrameSource(const wchar_t *name, const Clock &clock,
              MapView map = nullptr) noexcept;
  // Tests': the three names, the clock, the seams and the "start under
  // way" word (null: the product's; for the word, the module's).
  FrameSource(const wchar_t *frames, const wchar_t *readers,
              const wchar_t *wake, const Clock &clock, MapView map,
              OpenTable open_table,
              const std::atomic<uint64_t> *under_way = nullptr) noexcept;
  ~FrameSource();
  FrameSource(const FrameSource &) = delete;
  FrameSource &operator=(const FrameSource &) = delete;

  // One tick: opens when closed and not suspended, reads, lets go when told.
  // Writes every byte of the format's picture unless it returns Nothing; a
  // withheld tick returns Nothing with the neutral frame written. Which
  // placeholder follows the run's wait state and the process's "start
  // under way" word: a NotRunning tick carries the "Garim is not running"
  // picture, a Neutral one the neutral frame; while suspended the neutral
  // frame whatever kind is returned. A host frame is never drawn over.
  Delivered fill(Format format, uint8_t *dst, ReaderState &state) noexcept;
  // One look at the readers table for run `run` (the filter's
  // generation), on every wake-up of the streaming thread: once per frame
  // tick and on every slice of the wait. Each is a step of the run's wait
  // state, also when there is no table name or the open is paced or
  // refused. Does nothing while suspended or when `run` is not the current
  // run.
  void beat(uint64_t run) noexcept;
  // Lets go of all three, clearing the record, and opens nothing until
  // resume (Pause, Stop).
  void suspend() noexcept;
  // Allows opening again for run `run`; a new run starts with no record.
  void resume(uint64_t run) noexcept;
  // Lets go of Frames; the next tick may open again (a streaming run
  // ended). Clears the record and closes the table only when `run` is the
  // current run: Run starts a new thread only after the old one's handle
  // is signalled or after Stop advanced the run, so an older thread that
  // ends late never clears the new run's record.
  void close(uint64_t run) noexcept;
  // Called by the tests only while the filter does not start the host.
  // True once per stored wish: a beat of generation `run` found no readers
  // table (the open failed with ERROR_FILE_NOT_FOUND) while the current run
  // had neither decided nor been served. Clears the wish; `epoch` names the
  // run it was taken in. False while suspended or for another generation.
  bool take_start_wish(uint64_t run, uint64_t &epoch) noexcept;
  // Called by the tests only, as take_start_wish.
  // What the start step did, for the run `epoch` names; ignored when a
  // suspend or a new generation came in between. NotYet settles nothing;
  // every other outcome makes the run decided; Submitted also begins the
  // run's own start-up allowance from `stamp`.
  void settle_start(uint64_t epoch, StepOutcome outcome,
                    uint64_t stamp) noexcept;
  Counters counters() const noexcept;

private:
  // Yes: a view is held. NoSection: no object of that name exists. No:
  // anything else (no name, another error, a refused, unmappable or
  // wrong-header section).
  enum class Opened { Yes, NoSection, No };
  Opened open_locked() noexcept;
  void close_locked() noexcept;
  bool trusted_locked(HANDLE object) noexcept;
  // ERROR_SUCCESS, the system's error, or ERROR_ACCESS_DENIED for a table
  // refused for its owner, label or header (not absence: someone else's).
  DWORD open_table_locked() noexcept;
  // A new run: forgets the wish, the decision, the service and the wait.
  void begin_run_locked() noexcept;
  void open_wake_locked(uint64_t now) noexcept;
  void close_table_locked() noexcept;
  // Clears the record with the table open, closes the table, forgets.
  void release_record_locked() noexcept;
  // Hands a step's first look and changed beat to the run's wait state.
  void note_step_locked(bool reopened, const StepResult &result,
                        uint64_t now) noexcept;

  wchar_t name_[128] = {};
  wchar_t readers_name_[128] = {};
  wchar_t wake_name_[128] = {};
  Clock clock_;
  MapView map_;
  OpenTable open_table_;
  uint64_t allowance_ticks_;
  uint64_t timeout_ticks_; // GARIM_HOST_BEAT_TIMEOUT_MS
  uint64_t period_ticks_;  // GARIM_HOST_BEAT_PERIOD_MS
  mutable SRWLOCK lock_ = SRWLOCK_INIT;
  bool suspended_ = false;
  UniqueHandle section_;
  const uint8_t *view_ = nullptr;
  UniqueHandle readers_;
  uint8_t *table_ = nullptr;
  UniqueHandle wake_;
  RecordState record_;
  uint64_t run_ = 0;
  // A RUN is the time from a resume to the next suspend; the generation
  // (run_) outlives a Pause and Run, so runs are counted apart. The four
  // fields after it are the run's and are reset only where it advances,
  // not when a stream ends inside a run (close).
  uint64_t epoch_ = 0;
  bool wish_ = false;
  bool decided_ = false;
  bool served_ = false;
  WaitState wait_;
  const std::atomic<uint64_t> *under_way_;
  // The user's SID, read once from the effective token on the first open.
  alignas(void *) BYTE user_[SECURITY_MAX_SID_SIZE] = {};
  bool has_user_ = false;
  Counters counters_;
};

} // namespace garim
