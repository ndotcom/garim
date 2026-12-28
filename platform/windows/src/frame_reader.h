// SPDX-License-Identifier: GPL-3.0-or-later
//
// One tick of the filter's read of the frames section (ADR-0021,
// "Consistency" and "Freshness"), over a view it is given: no handle, no
// mapping, no clock of its own, so a test drives it over a byte array with
// a fake clock and a seam between the two sequence checks.
//
// What it returns is what the tick delivers: a host frame converted into
// the sample, the neutral frame, the "Garim is not running" picture (ADR-0012
// rule 1; this reader leaves the neutral frame for it and FrameSource draws
// the picture once the tick's kind is final), or nothing at all. It never
// returns HostFrame after a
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

// Which placeholder a streaming run shows on a tick with no fresh host frame
// (ADR-0021, "Freshness"; ADR-0012 rule 1): the neutral frame while the
// run's latest sign that a host may feed soon is less than the start-up
// allowance old, or while the process's word holds a stamp that counts;
// otherwise the "Garim is not running" picture. Nothing ends a count early.
//
// The signs, each an event (a state that stays gives one sign, never one
// per tick), and the time each counts from:
//  1. a delivered host frame, or a tick on which the host was seen to lap
//     this reader: that tick;
//  2. a header that says "starting" on a tick, unless the run's previous
//     header read also said it and no tick since found the frames name gone
//     (`starting`): that tick. A host frozen while starting gives one such
//     sign in a run, and at most two more from gaps (the "starting" sign
//     arms one; a first look not yet made arms another);
//  3. a resting host's proof (a change of its beat while the run is not
//     served; ADR-0021, "Freshness": a resting host's beat is proof of a
//     start): the run's first look at a held table, once in a run
//     (`proof_spent`), and only while that look is inside the allowance;
//  4. a gap: a step of the streaming thread more than the beat timeout after
//     the run's last one (a sleep, a suspended process, a stalled machine;
//     the thread otherwise steps at least every beat period): that step,
//     but only when armed, by a sign of kind 1 or 2, a changed beat or the
//     run's first look since the last gap sign. A dead host whose beat has
//     stopped gives at most one gap sign per sign of its own.
// The process's word (a start by any filter of this process) is a second
// time beside the sign (`remembered`): the run counts from its stamp while
// that stamp counts; a cleared word ends the word's own count and never
// shortens a sign's. The run's own start puts its stamp there from any
// state. Owned by the FrameSource and forgotten at Pause and Stop. Two
// filters of one process can show different placeholders: intended, each
// follows what its own run saw.
struct WaitState {
  bool has_sign = false;    // a sign was taken in this run
  uint64_t sign = 0;        // the latest sign's time
  uint64_t remembered = 0;  // the word's stamp the run counts from; 0: none
  bool starting = false;    // the last header read said "starting"
  bool looked = false;      // the run had its first look at a held table
  uint64_t first_look = 0;  // its time; anchor of the proof and the bound
  bool proof = false;       // a proof is pending (an event, used up once)
  bool proof_spent = false; // the run's one count from a proof was begun
  bool proved = false;      // a proof reached the run (used up or dropped)
  bool stepped = false;     // the run made a step
  uint64_t last_step = 0;   // its time
  bool armed = false;       // a gap would give a sign
};

// The run's own start, stamped `stamp`, from any state.
void begin_own_start(WaitState &wait, uint64_t stamp) noexcept;

// A step of the streaming thread at `now`: a gap sign when it comes more
// than `gap_ticks` after the run's last step and the gap is armed. Called
// by every beat and by the tick, before that tick's own signs.
void note_step(WaitState &wait, uint64_t now, uint64_t gap_ticks) noexcept;
// The first step on a held table since the wait state was reset; it arms a
// gap. Later calls change nothing, so a stream restarted inside a run does
// not move it.
void note_first_look(WaitState &wait, uint64_t now) noexcept;
// The host's beat was seen to change: it arms a gap, served or not.
void note_beat_changed(WaitState &wait) noexcept;
// The host's beat was seen to change: a proof. Not kept for a served run.
void note_proof(WaitState &wait, bool served) noexcept;
// Whether a tick that chose `kind` delivers nothing instead: a NotRunning
// tick of a run that has taken no sign and holds no word's stamp, holds the
// table (`holding`), under no "stopping" header, with no proof since its
// first look, less than `bound_ticks` after that look. A clock earlier than
// the look withholds nothing. The caller adds that the run was never
// served.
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
// `dst` holds the neutral frame (so a tick the caller withholds leaves it);
// it never draws the "not running" picture. `under_way` is the process's
// word, loaded before the clock is read (0: no start). `gap_ticks` is the
// gap's threshold (note_step). `between_checks`, when given, runs after the
// copy and before the second sequence check (the tests' seam).
TickResult read_tick(const uint8_t *view, Format format, uint8_t *dst,
                     ReaderState &state, WaitState &wait, uint64_t under_way,
                     const Clock &clock, uint64_t allowance_ticks,
                     uint64_t gap_ticks,
                     void (*between_checks)(void *) = nullptr,
                     void *seam = nullptr) noexcept;

// The placeholder's kind on a tick with no trusted view (no section, a
// refused one, one that cannot be mapped, or a paused filter); `no_section`:
// the frames name did not exist, which clears the "starting" bit. The
// caller fills the sample with fill_neutral.
Delivered absent_tick(WaitState &wait, uint64_t under_way, const Clock &clock,
                      uint64_t allowance_ticks, uint64_t gap_ticks,
                      bool no_section) noexcept;

} // namespace garim
