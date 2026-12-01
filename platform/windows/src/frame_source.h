// SPDX-License-Identifier: GPL-3.0-or-later
//
// The filter's hold on the host's frames section (ADR-0021): open by name,
// read only; trust it only when its owner is the user the filter runs as
// (compared by value) and it carries a mandatory label of medium or higher;
// map it, check its header, and read one frame per tick through
// frame_reader. It creates nothing and writes nothing.
//
// It keeps the view between ticks while the frames are fresh and lets go
// when a tick finds nothing fresh, when the filter pauses or stops
// (suspend), and when a streaming run ends (close). While closed it opens
// again on every tick, without a throttle, as OBS's filter does
// (plugins/win-dshow/virtualcam-module/virtualcam-filter.cpp L216-218 at
// 6b65810: `if (!vq) vq = video_queue_open();` per frame) and softcam does
// (DShowSoftcam.cpp L338-348 at fa38d89), so a restarted host is picked up
// at the next tick. A running consumer stuck inside its renderer's Receive
// keeps the view while it is stuck, as ADR-0021 accepts.
//
// One lock guards the handle, the view and the suspended flag. A tick holds
// it for at most one open and one conversion (page-ins included) and never
// across GetBuffer or Receive, so Pause and Stop wait at most that long.
// The source is used by a run's streaming thread and, briefly, by an older
// thread stopped from inside Receive; the lock covers both.
#pragma once

#include "com_util.h"
#include "frame_reader.h"
#include "garim_transport.h"
#include "media_types.h"

#include <windows.h>

#include <cstdint>

namespace garim {

// The access the filter opens the section with: map for reading, and read
// the owner and label. Nothing that writes.
inline constexpr DWORD kFramesAccess = FILE_MAP_READ | READ_CONTROL;

// The start-up allowance of ADR-0012 rule 1. Not measured: it has no
// visible effect until the "Garim is not running" picture of issue #163
// exists, since both placeholders are the neutral frame until then; it is
// set from phase 2's start-up measurement before that picture ships.
inline constexpr uint64_t kStartAllowanceMs = 10000;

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

  struct Counters {
    uint64_t opened = 0;         // views mapped and accepted
    uint64_t refused_trust = 0;  // owner, label, or the check itself failed
    uint64_t refused_map = 0;    // the view could not be mapped
    uint64_t refused_header = 0; // the header is not this layout
    bool holding = false;        // a view is held now
  };

  // The product's: QueryPerformanceCounter, MapViewOfFile. `name` is
  // copied; a null name or one longer than 127 characters opens nothing
  // (tests pass their own).
  explicit FrameSource(const wchar_t *name = GARIM_FRAMES_NAME) noexcept;
  // Tests' clock, and map (null: the product's).
  FrameSource(const wchar_t *name, const Clock &clock,
              MapView map = nullptr) noexcept;
  ~FrameSource();
  FrameSource(const FrameSource &) = delete;
  FrameSource &operator=(const FrameSource &) = delete;

  // One tick: opens when closed and not suspended, reads, lets go when told.
  // Writes every byte of the format's picture unless it returns Nothing.
  Delivered fill(Format format, uint8_t *dst, ReaderState &state) noexcept;
  // Lets go and opens nothing until resume (Pause, Stop).
  void suspend() noexcept;
  void resume() noexcept;
  // Lets go; the next tick may open again (a streaming run ended).
  void close() noexcept;
  Counters counters() const noexcept;

private:
  bool open_locked() noexcept;
  void close_locked() noexcept;

  wchar_t name_[128] = {};
  Clock clock_;
  MapView map_;
  uint64_t allowance_ticks_;
  mutable SRWLOCK lock_ = SRWLOCK_INIT;
  bool suspended_ = false;
  UniqueHandle section_;
  const uint8_t *view_ = nullptr;
  // The user's SID, read once from the effective token on the first open.
  alignas(void *) BYTE user_[SECURITY_MAX_SID_SIZE] = {};
  bool has_user_ = false;
  Counters counters_;
};

} // namespace garim
