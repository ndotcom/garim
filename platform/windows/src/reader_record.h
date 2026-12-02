// SPDX-License-Identifier: GPL-3.0-or-later
//
// The filter's record in the host's readers table (ADR-0021, "Readers", and
// its amendments of 2026-12-02), over the table's bytes and a clock value it
// is given: no handle, no mapping, no clock of its own, so a test drives it
// over a byte array with a fake clock and a seam before each increment.
//
// What it writes, and nothing else: a token word it read as 0, by
// compare-and-swap (a claim); its own token back to 0, by compare-and-swap
// (a clear); the heartbeat word of a record whose token it read as its own
// immediately before, by interlocked increment. An increment can land in a
// record the host freed and another reader claimed in that instant; there it
// reads as a change and nothing more. Every load of the table is
// ReadAcquire or ReadNoFence, every store an interlocked operation, which
// Microsoft documents for variables in memory shared between processes
// ("Interlocked Variable Access"); for processes of different
// architectures sharing one variable it documents nothing either way
// (platform/windows/README.md, "Readers").
//
// It judges the host by its beat (`host_beat`), on the reader's own clock:
// no change for more than the timeout and it lets go, without clearing its
// record and remembering the beat; it holds again only once the beat
// differs from the remembered value.
#pragma once

#include <cstddef>
#include <cstdint>

namespace garim {

// What the caller must hold after a step.
enum class Link {
  Closed,  // nothing open: the first open of a run comes next
  Holding, // Readers (and Wake, if it opened) kept open
  LetGo,   // nothing open; the beat is remembered
};

// What one FrameSource remembers of its record; a new run and a suspend
// start from a value-initialised one.
struct RecordState {
  Link link = Link::Closed;
  bool counted = false;         // holds a record
  uint32_t record = 0;          // its index, below GARIM_RECORD_COUNT
  uint32_t token = 0;           // its token, nonzero while counted
  uint64_t run = 0;             // the run (generation) that claimed it
  bool has_beat = false;        // beat_seen holds a value
  uint32_t beat_seen = 0;       // the host's beat when last looked at
  uint64_t beat_changed_at = 0; // the reader's clock when it last changed
  uint64_t next_try = 0;        // the glue opens nothing before this
  uint64_t wake_next_try = 0;   // nor Wake again, after a failed open
};

struct StepResult {
  Link link;
  bool set_wake; // the caller sets Wake, after the step (the token stored)
  // The beat differs from a value this record state saw before (the first
  // value seen is no change): proof that the host lives (ADR-0021,
  // "Freshness").
  bool beat_changed;
};

// The token source and the tests' seam.
struct RecordHooks {
  // A new token for each claim; the step replaces 0 by 1.
  uint32_t (*make_token)(void *context);
  // Runs after the token was read as ours and before the increment; null
  // in the product.
  void (*between)(void *context, uint32_t record);
  void *context;
};

// A step with the table just opened (the first open of a run) or held. It
// looks at the beat first (a change, or none seen yet: remembered with
// `now`), then counts (the increment, if the record still holds our token)
// or claims (first free record from 0, compare-and-swap 0 -> a new token; a
// lost swap moves on; a full table leaves it uncounted, to try again on the
// next step), then judges: LetGo when the beat has not changed for more
// than `timeout_ticks`, else Holding: a first open of a run on a dead table
// holds for the timeout and one look. set_wake on every claim. `table` is
// GARIM_READERS_SECTION_SIZE bytes, 4-byte aligned, whose header passed
// readers_header_ok.
StepResult step_open(uint8_t *table, RecordState &state, uint64_t run,
                     uint64_t now, uint64_t timeout_ticks,
                     const RecordHooks &hooks) noexcept;

// A step in the let-go state with the table just opened again. The beat
// equal to the remembered value: LetGo (the caller closes again in this
// step), nothing written. Different: remembered with `now`, then counts on
// if our token is still in our record, else claims; Holding. set_wake
// always.
StepResult step_reopened(uint8_t *table, RecordState &state, uint64_t run,
                         uint64_t now, const RecordHooks &hooks) noexcept;

// Swaps our token to 0 if `run` claimed a record we still count, with the
// table open (`table` not null); forgets the record either way.
void clear(uint8_t *table, RecordState &state, uint64_t run) noexcept;

// A token from the output function of splitmix's next() (Sebastiano
// Vigna, https://prng.di.unimi.it/splitmix.c, dedicated to the public
// domain; THIRD_PARTY.md): its two xor-shift-multiply steps with their
// constants and the final xor-shift, applied over each input in turn and
// folded to 32 bits; never 0. Its state increment is not taken. Unique, not
// secret (ADR-0021's amendment: no random-number call inside another
// program's sandbox); no address goes in, since the table is readable by
// processes that cannot read the reader's memory.
uint32_t mix_token(uint64_t qpc, uint32_t pid, uint32_t tid,
                   uint32_t counter) noexcept;

// Whether `len` bytes of a readers table are the layout this filter was
// built for: garim-vcam's readers identity check mirrored (layout.rs,
// `check_identity` with READERS_IDENTITY): at least the header, magic,
// layout version, header size, record count and record size, and at least
// the section's size. The beat and the reserved words are not looked at.
bool readers_header_ok(const uint8_t *bytes, size_t len) noexcept;

// `ms` in counts of `frequency`, exact and without overflow while
// frequency / 1000 * ms fits in 64 bits: for every ms up to 10 000 (the
// start-up allowance, the longest asked for) with any frequency below
// 2^50 counts a second.
uint64_t ms_to_ticks(uint64_t frequency, uint64_t ms) noexcept;

// The next wake-up of a wait that ends at `deadline` (QPC counts):
// `deadline` itself, the last, when it is at most `slice` away (or past),
// else `now + slice`.
struct SliceStep {
  int64_t due;
  bool last;
};
SliceStep next_slice(int64_t now, int64_t deadline, int64_t slice) noexcept;

} // namespace garim
