// SPDX-License-Identifier: GPL-3.0-or-later
//
// One tick of the filter's read of the frames section (ADR-0021,
// "Consistency" and "Freshness"), over a view it is given: no handle, no
// mapping, no clock of its own, so a test drives it over a byte array with
// a fake clock and a seam between the two sequence checks.
//
// What it returns is what the tick delivers: a host frame converted into
// the sample, the neutral frame, the "Garim is not running" picture (ADR-0012
// rule 1; until the drawing of issue #163 exists both placeholders are the
// neutral frame), or nothing at all. It never returns HostFrame after a
// failed second check, never leaves a partly converted sample to be
// delivered, and never lets a real frame be shown once its stamp is older
// than the freshness limit: a tick that cannot read a consistent frame
// delivers nothing only while the last frame delivered is still fresh, so
// a frame stays on screen at most the limit plus one tick interval.
#pragma once

#include "media_types.h"

#include <cstdint>

namespace garim {

enum class Delivered { HostFrame, Neutral, NotRunning, Nothing };

// What one streaming run remembers between ticks; a new run starts from a
// value-initialised one.
struct ReaderState {
  bool has_last = false;     // a host frame was delivered in this run
  uint64_t last_stamp = 0;   // its stamp
  bool saw_starting = false; // the header said "starting" in this run
  uint64_t starting_since = 0;
  bool allowance_over = false; // latched for the rest of the run
  bool has_published = false;  // a published value was loaded in this run
  uint32_t last_published = 0; // the last one loaded, on the previous tick
};

// QPC counts, from a function so tests can step them.
struct Clock {
  uint64_t (*now)(void *context);
  void *context;
  uint64_t frequency;
};

struct TickResult {
  Delivered delivered;
  // False when the caller must let go of the section: nothing fresh was
  // seen in it. Only HostFrame, Nothing and the lapped reader's Neutral
  // keep it.
  bool keep_open;
};

// One tick over a trusted view of GARIM_FRAMES_SECTION_SIZE bytes whose
// header passed check_frames_header. Writes all of `dst` (the format's
// picture) unless it returns Nothing. `between_checks`, when given, runs
// after the copy and before the second sequence check (the tests' seam).
TickResult read_tick(const uint8_t *view, Format format, uint8_t *dst,
                     ReaderState &state, const Clock &clock,
                     uint64_t allowance_ticks,
                     void (*between_checks)(void *) = nullptr,
                     void *seam = nullptr) noexcept;

// The placeholder's kind on a tick with no trusted view (no section, a
// refused one, one that cannot be mapped, or a paused filter). The caller
// fills the sample with fill_neutral.
Delivered absent_tick(ReaderState &state, const Clock &clock,
                      uint64_t allowance_ticks) noexcept;

} // namespace garim
