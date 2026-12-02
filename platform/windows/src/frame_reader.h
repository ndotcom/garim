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
// a frame stays on screen at most the limit plus one tick interval. The
// only other ticks that deliver nothing are withheld ones (`withheld`): one
// stretch in a run, beginning at its first look at a readers table, for at
// most the same limit, never in a run the host has served.
#pragma once

#include "media_types.h"

#include <cstdint>

namespace garim {

enum class Delivered { HostFrame, Neutral, NotRunning, Nothing };

// What one streaming thread's reads remember between ticks; a new thread
// starts from a value-initialised one.
struct ReaderState {
  bool has_last = false;       // a host frame was delivered in this run
  uint64_t last_stamp = 0;     // its stamp
  bool has_published = false;  // a published value was loaded in this run
  uint32_t last_published = 0; // the last one loaded, on the previous tick
};

// Which start-up allowance a streaming run counts (ADR-0021, "Freshness"):
// none yet (Fresh), one running from `since` (Counting), or one that ran out
// (Over, left only by the run's own start). A run counts from the first of
// these it sees: the process's word holding a stamp still inside its
// allowance (a start by any filter of this process), or a header that says
// "starting". If the run counts from a stamp, has seen no header say
// "starting", and finds the word cleared (that start failed before creating
// the host), it is Fresh again. The run's own start counts from its stamp
// from any state. Owned by the FrameSource and forgotten at Pause and Stop.
// Two filters of one process can show different placeholders (one counting
// from a header, one from a later stamp): intended, each follows what its
// own run saw.
//
// A third thing a run may count from (ADR-0021, "Freshness": a resting
// host's beat is proof of a start): a host resting in the tray holds the
// readers table and creates Frames only once its camera is open. A change
// of its beat seen while the run is not served (a proof) puts a Fresh run
// in Counting from the run's first look at a held table, if that look is
// still inside the allowance; once in a run (`proof_spent`), and the count
// ends (Fresh) when the filter lets go of the table, unless a header or a
// start counts. A count from a proof is the one with `remembered == 0` and
// no header said "starting".
enum class Wait : uint8_t { Fresh, Counting, Over };
struct WaitState {
  Wait wait = Wait::Fresh;
  uint64_t since = 0;       // Counting: the allowance runs from here
  uint64_t remembered = 0;  // the word's stamp counted from; 0: none
  bool header_said = false; // a header said "starting" in this run
  bool looked = false;      // the run had its first look at a held table
  uint64_t first_look = 0;  // its time; anchor of the allowance and the bound
  bool proof = false;       // a proof is pending (an event, used up once)
  bool proof_spent = false; // the run's one count from a proof was begun
  bool proved = false;      // a proof reached the run (used up or dropped)
};

// The run's own start, stamped `stamp`, from any state.
void begin_own_start(WaitState &wait, uint64_t stamp) noexcept;

// The first step on a held table since the wait state was reset; later
// calls change nothing, so a stream restarted inside a run does not move it.
void note_first_look(WaitState &wait, uint64_t now) noexcept;
// The host's beat was seen to change. Not kept for a served run.
void note_proof(WaitState &wait, bool served) noexcept;
// The filter let go of the table: a count from a proof ends (Fresh), and a
// proof still pending is dropped, so a beat that stood still past the
// timeout never turns the run neutral on the strength of an older change.
void note_let_go(WaitState &wait) noexcept;
// Whether a tick that chose `kind` delivers nothing instead: a NotRunning
// tick of a Fresh run that holds the table (`holding`), under no "stopping"
// header, with no proof since its first look, less than `bound_ticks` after
// that look. A clock earlier than the look withholds nothing. The caller
// adds that the run was never served.
bool withheld(const WaitState &wait, Delivered kind, bool holding,
              bool stopping, uint64_t now, uint64_t bound_ticks) noexcept;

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
  // The host served this tick: its header said "starting", a host frame
  // was delivered, or the published value moved (a lapped reader). A run
  // once served starts no host of its own.
  bool served;
  // The header said "stopping" on this tick: nothing is withheld.
  bool stopping;
};

// One tick over a trusted view of GARIM_FRAMES_SECTION_SIZE bytes whose
// header passed check_frames_header. Writes all of `dst` (the format's
// picture) unless it returns Nothing; after any outcome but HostFrame,
// `dst` holds the neutral frame (so a tick the caller withholds leaves it).
// `under_way` is the process's word, loaded before the clock is read (0: no
// start). `between_checks`, when given, runs after the copy and before the
// second sequence check (the tests' seam).
TickResult read_tick(const uint8_t *view, Format format, uint8_t *dst,
                     ReaderState &state, WaitState &wait, uint64_t under_way,
                     const Clock &clock, uint64_t allowance_ticks,
                     void (*between_checks)(void *) = nullptr,
                     void *seam = nullptr) noexcept;

// The placeholder's kind on a tick with no trusted view (no section, a
// refused one, one that cannot be mapped, or a paused filter). The caller
// fills the sample with fill_neutral.
Delivered absent_tick(WaitState &wait, uint64_t under_way, const Clock &clock,
                      uint64_t allowance_ticks) noexcept;

} // namespace garim
