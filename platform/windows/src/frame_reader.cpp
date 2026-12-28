// SPDX-License-Identifier: GPL-3.0-or-later
//
// The read follows ADR-0021's sequence rule: the published value with an
// acquiring load, the slot's sequence equal to it, a full barrier, the stamp
// and the pixels, a full barrier, the sequence equal again. Plain loads only
// (ReadAcquire, ReadNoFence: winnt.h's loads the compiler may not merge or
// split): the view is read-only, and an interlocked operation on it would
// fault. ADR-0021 asks for a full barrier after the first check and after
// the copy; the same source runs as ARM64 and ARM64EC code (the Arm64X DLL)
// and as x86 code emulated on ARM, and the barriers order the reads in all
// of them. Their absence cannot be shown by a test, which steps the writer
// in program order on one thread; review keeps them.

#include "frame_reader.h"

#include "convert.h"
#include "garim_transport.h"
#include "section_check.h"

#include <windows.h>

#include <cstring>

namespace garim {

namespace {

const volatile LONG *word_at(const uint8_t *view, size_t offset) noexcept {
  return reinterpret_cast<const volatile LONG *>(view + offset);
}

size_t slot_offset(uint32_t published) noexcept {
  return GARIM_FRAMES_HEADER_SIZE +
         static_cast<size_t>((published / 2) % GARIM_SLOT_COUNT) *
             GARIM_SLOT_SIZE;
}

uint32_t sequence_of(const uint8_t *view, size_t slot) noexcept {
  return static_cast<uint32_t>(
      ReadNoFence(word_at(view, slot + GARIM_SLOT_OFFSET_SEQUENCE)));
}

// A stamp `t` the run may count from: set, and inside its allowance or
// later than `now` (another filter stamped it after this tick's clock).
bool counts(uint64_t t, uint64_t now, uint64_t allowance_ticks) noexcept {
  return t != 0 && (t > now || now - t < allowance_ticks);
}

// Takes a sign at `t`; never moves the latest sign back.
void take_sign(WaitState &w, uint64_t t) noexcept {
  if (!w.has_sign || !(w.sign > t)) {
    w.sign = t;
  }
  w.has_sign = true;
}

// A delivered host frame, or the host seen to lap this reader: a sign, and
// it arms a gap.
void note_host_frame(WaitState &w, uint64_t now) noexcept {
  take_sign(w, now);
  w.armed = true;
}

// On every tick that reads a header: a sign at the first tick that says
// "starting" after one that did not (or after the frames name was gone),
// never on every tick of a long start.
void note_header(WaitState &w, bool said_starting, uint64_t now) noexcept {
  if (said_starting && !w.starting) {
    take_sign(w, now);
    w.armed = true;
  }
  w.starting = said_starting;
}

// A tick that found no frames section under the name: only a live host
// makes and removes that section, so its next "starting" is a new start.
void note_no_section(WaitState &w) noexcept { w.starting = false; }

// Only on a tick with no fresh frame to show. The gap is judged first, with
// the `now` the kind is chosen with.
Delivered placeholder_kind(WaitState &w, uint64_t now, uint64_t allowance_ticks,
                           uint64_t gap_ticks, uint64_t under_way) noexcept {
  note_step(w, now, gap_ticks);
  // A stamp still in the word but older than the allowance changes nothing.
  if (counts(under_way, now, allowance_ticks)) {
    w.remembered = under_way;
  } else if (under_way == 0) {
    w.remembered = 0;
  }
  // A proof is used up here, the one place a placeholder's kind is chosen.
  // It counts once in a run, from the first look, and only while that look
  // is inside the allowance (a clock earlier than the look wraps the
  // difference and counts nothing).
  if (w.proof) {
    w.proof = false;
    w.proved = true;
    if (!w.proof_spent && w.looked && now - w.first_look < allowance_ticks) {
      take_sign(w, w.first_look);
      w.proof_spent = true;
    }
  }
  const bool sign_counts =
      w.has_sign && (w.sign > now || now - w.sign < allowance_ticks);
  return sign_counts || counts(w.remembered, now, allowance_ticks)
             ? Delivered::Neutral
             : Delivered::NotRunning;
}

TickResult no_fresh_frame(Format format, uint8_t *dst, WaitState &w,
                          uint64_t now, uint64_t allowance_ticks,
                          uint64_t gap_ticks, uint64_t under_way,
                          bool served) noexcept {
  fill_neutral(format, dst);
  return {placeholder_kind(w, now, allowance_ticks, gap_ticks, under_way),
          false, served, false};
}

enum class Try { Failed, Stale, Delivered };

// One try at the newest slot. `stamp`, and `now` (the clock read after the
// second check), are set when Delivered.
Try try_slot(const uint8_t *view, uint32_t p, Format format, uint8_t *dst,
             const Clock &clock, uint64_t limit, void (*between_checks)(void *),
             void *seam, uint64_t &stamp, uint64_t &now) noexcept {
  const size_t slot = slot_offset(p);
  if (sequence_of(view, slot) != p) {
    return Try::Failed;
  }
  MemoryBarrier();
  // The layout stores the stamp as one 64-bit value; on x86 this copy may
  // be two loads, and a torn pair is caught by the second check.
  std::memcpy(&stamp, view + slot + GARIM_SLOT_OFFSET_STAMP, sizeof(stamp));
  // A stamp already stale skips the conversion only (cost); the second
  // check still decides whether this was a stale frame or a failed try.
  const bool fresh_before = is_fresh(stamp, clock.now(clock.context), limit);
  if (fresh_before) {
    convert_bgra(format, view + slot + GARIM_SLOT_HEADER_SIZE, dst);
  }
  if (between_checks != nullptr) {
    between_checks(seam);
  }
  MemoryBarrier();
  if (sequence_of(view, slot) != p) {
    return Try::Failed;
  }
  if (!fresh_before) {
    return Try::Stale;
  }
  // The clock is read after the second check, so a frame that aged past the
  // limit during the copy is not shown.
  const uint64_t after = clock.now(clock.context);
  if (!is_fresh(stamp, after, limit)) {
    return Try::Stale;
  }
  now = after;
  return Try::Delivered;
}

} // namespace

void begin_own_start(WaitState &w, uint64_t stamp) noexcept {
  w.remembered = stamp;
}

void note_step(WaitState &w, uint64_t now, uint64_t gap_ticks) noexcept {
  if (w.stepped && now > w.last_step && now - w.last_step > gap_ticks &&
      w.armed) {
    take_sign(w, now);
    w.armed = false;
  }
  w.stepped = true;
  w.last_step = now;
}

void note_first_look(WaitState &w, uint64_t now) noexcept {
  if (!w.looked) {
    w.looked = true;
    w.first_look = now;
    w.armed = true;
  }
}

void note_beat_changed(WaitState &w) noexcept { w.armed = true; }

void note_proof(WaitState &w, bool served) noexcept {
  if (!served) {
    w.proof = true;
  }
}

bool withheld(const WaitState &w, Delivered kind, bool holding, bool stopping,
              uint64_t now, uint64_t bound_ticks) noexcept {
  // `now` earlier than the look cannot happen (one clock, read later under
  // the same lock); if it did, the difference wraps and nothing is withheld.
  return kind == Delivered::NotRunning && !w.has_sign && w.remembered == 0 &&
         !w.proved && holding && !stopping && w.looked &&
         now - w.first_look < bound_ticks;
}

TickResult read_tick(const uint8_t *view, Format format, uint8_t *dst,
                     ReaderState &s, WaitState &w, uint64_t under_way,
                     const Clock &clock, uint64_t allowance_ticks,
                     uint64_t gap_ticks, void (*between_checks)(void *),
                     void *seam) noexcept {
  const uint64_t limit = limit_ticks(clock.frequency);
  const uint32_t host_state = static_cast<uint32_t>(
      ReadNoFence(word_at(view, GARIM_FRAMES_OFFSET_HOST_STATE)));
  const bool starting = host_state == GARIM_HOST_STARTING;
  if (starting) {
    // The gap is judged before this tick's own sign arms the next one.
    const uint64_t now = clock.now(clock.context);
    note_step(w, now, gap_ticks);
    note_header(w, true, now);
  } else {
    note_header(w, false, 0);
  }
  // Any other value than starting or stopping reads as running: the
  // frames' stamps decide.
  if (host_state == GARIM_HOST_STOPPING) {
    // The host is leaving and still beats until its process ends: a proof
    // seen now begins no count. The kind is chosen as on any tick with no
    // fresh frame: a camera change writes "stopping" as a quit does.
    if (w.proof) {
      w.proof = false;
      w.proved = true;
    }
    TickResult result =
        no_fresh_frame(format, dst, w, clock.now(clock.context),
                       allowance_ticks, gap_ticks, under_way, false);
    result.stopping = true;
    return result;
  }
  const uint32_t previous = s.last_published;
  const bool had_previous = s.has_published;
  bool moved = false;
  uint32_t first = 0;
  for (int attempt = 0; attempt < 2; ++attempt) {
    const uint32_t p = static_cast<uint32_t>(
        ReadAcquire(word_at(view, GARIM_FRAMES_OFFSET_PUBLISHED)));
    if (attempt == 0) {
      first = p;
    } else if (p != first) {
      moved = true;
    }
    s.has_published = true;
    s.last_published = p;
    uint64_t stamp = 0;
    uint64_t delivered_at = 0;
    const Try got = try_slot(view, p, format, dst, clock, limit, between_checks,
                             seam, stamp, delivered_at);
    // A consistent but stale slot is the answer, unless the host has
    // published since: then the second try takes the newer frame.
    if (got == Try::Stale &&
        (attempt == 1 || static_cast<uint32_t>(ReadAcquire(word_at(
                             view, GARIM_FRAMES_OFFSET_PUBLISHED))) == p)) {
      return no_fresh_frame(format, dst, w, clock.now(clock.context),
                            allowance_ticks, gap_ticks, under_way, starting);
    }
    if (got == Try::Delivered) {
      s.has_last = true;
      s.last_stamp = stamp;
      note_step(w, delivered_at, gap_ticks);
      note_host_frame(w, delivered_at);
      return {Delivered::HostFrame, true, true, false};
    }
  }
  // Both tries failed. `dst` may hold a torn conversion and is never
  // delivered as it is. A published value that moves proves a running host
  // that lapped this reader: such a host serves the run.
  const bool lapped = moved || (had_previous && first != previous);
  const bool served = starting || lapped;
  const uint64_t now = clock.now(clock.context);
  if (s.has_last && is_fresh(s.last_stamp, now, limit)) {
    // Not delivered; neutral all the same, so the torn bytes do not stay in
    // a buffer the consumer owns. No step is noted: such a tick lies within
    // the freshness limit of a tick that delivered and noted its step.
    fill_neutral(format, dst);
    return {Delivered::Nothing, true, served, false};
  }
  // The lapped reader: Neutral, whatever the allowance says, and the
  // section is kept. A lap proves a running host: a sign.
  if (lapped) {
    note_step(w, now, gap_ticks);
    note_host_frame(w, now);
    fill_neutral(format, dst);
    return {Delivered::Neutral, true, served, false};
  }
  // A sequence that never matches under a published value that never
  // moves: a broken section, judged as one with no fresh frame.
  return no_fresh_frame(format, dst, w, now, allowance_ticks, gap_ticks,
                        under_way, served);
}

Delivered absent_tick(WaitState &w, uint64_t under_way, const Clock &clock,
                      uint64_t allowance_ticks, uint64_t gap_ticks,
                      bool no_section) noexcept {
  if (no_section) {
    note_no_section(w);
  }
  return placeholder_kind(w, clock.now(clock.context), allowance_ticks,
                          gap_ticks, under_way);
}

} // namespace garim
