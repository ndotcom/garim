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

// On every tick whose header says "starting", whatever the tick delivers:
// the count begins at the tick that sees the header, unless the word's
// stamp counts, which is preferred. A count already running is not moved.
void note_header(WaitState &w, uint64_t now, uint64_t under_way,
                 uint64_t allowance_ticks) noexcept {
  w.header_said = true;
  if (w.wait == Wait::Fresh) {
    const bool stamped = counts(under_way, now, allowance_ticks);
    w.wait = Wait::Counting;
    w.since = stamped ? under_way : now;
    w.remembered = stamped ? under_way : 0;
  }
}

// Only on a tick with no fresh frame to show. A fresh frame and the lapped
// reader's Neutral leave the state alone.
Delivered placeholder_kind(WaitState &w, uint64_t now, uint64_t allowance_ticks,
                           uint64_t under_way) noexcept {
  if (w.wait == Wait::Fresh && counts(under_way, now, allowance_ticks)) {
    w.wait = Wait::Counting;
    w.since = under_way;
    w.remembered = under_way;
  }
  // A proof is used up here, the one place a placeholder's kind is chosen,
  // after the word (which wins on one tick) and after a "starting" header
  // on this tick was noted. It counts once in a run, from the first look,
  // and only while that look is inside the allowance.
  if (w.proof) {
    w.proof = false;
    w.proved = true;
    if (w.wait == Wait::Fresh && !w.proof_spent && w.looked &&
        now - w.first_look < allowance_ticks) {
      w.wait = Wait::Counting;
      w.since = w.first_look;
      w.remembered = 0;
      w.proof_spent = true;
    }
  }
  if (w.wait != Wait::Counting) {
    return Delivered::NotRunning;
  }
  if (!(w.since > now) && now - w.since >= allowance_ticks) {
    w.wait = Wait::Over;
    return Delivered::NotRunning;
  }
  // The start counted from failed before creating the host (its stamp was
  // cleared), and no header said "starting": the run may count again.
  if (w.remembered != 0 && under_way == 0 && !w.header_said) {
    w.wait = Wait::Fresh;
    w.remembered = 0;
    return Delivered::NotRunning;
  }
  return Delivered::Neutral;
}

TickResult no_fresh_frame(Format format, uint8_t *dst, WaitState &w,
                          uint64_t now, uint64_t allowance_ticks,
                          uint64_t under_way, bool served) noexcept {
  fill_neutral(format, dst);
  return {placeholder_kind(w, now, allowance_ticks, under_way), false, served,
          false};
}

enum class Try { Failed, Stale, Delivered };

// One try at the newest slot. `stamp` is set when Delivered.
Try try_slot(const uint8_t *view, uint32_t p, Format format, uint8_t *dst,
             const Clock &clock, uint64_t limit, void (*between_checks)(void *),
             void *seam, uint64_t &stamp) noexcept {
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
  // The clock is read after the second check, so a frame that aged past the
  // limit during the copy is not shown.
  if (!fresh_before || !is_fresh(stamp, clock.now(clock.context), limit)) {
    return Try::Stale;
  }
  return Try::Delivered;
}

} // namespace

void begin_own_start(WaitState &w, uint64_t stamp) noexcept {
  w.wait = Wait::Counting;
  w.since = stamp;
  w.remembered = stamp;
}

void note_first_look(WaitState &w, uint64_t now) noexcept {
  if (!w.looked) {
    w.looked = true;
    w.first_look = now;
  }
}

void note_proof(WaitState &w, bool served) noexcept {
  if (!served) {
    w.proof = true;
  }
}

void note_let_go(WaitState &w) noexcept {
  if (w.wait == Wait::Counting && w.remembered == 0 && !w.header_said) {
    w.wait = Wait::Fresh;
  }
  if (w.proof) {
    w.proof = false;
    w.proved = true;
  }
}

bool withheld(const WaitState &w, Delivered kind, bool holding, bool stopping,
              uint64_t now, uint64_t bound_ticks) noexcept {
  // `now` earlier than the look cannot happen (one clock, read later under
  // the same lock); if it did, the difference wraps and nothing is withheld.
  return kind == Delivered::NotRunning && w.wait == Wait::Fresh && !w.proved &&
         holding && !stopping && w.looked && now - w.first_look < bound_ticks;
}

TickResult read_tick(const uint8_t *view, Format format, uint8_t *dst,
                     ReaderState &s, WaitState &w, uint64_t under_way,
                     const Clock &clock, uint64_t allowance_ticks,
                     void (*between_checks)(void *), void *seam) noexcept {
  const uint64_t limit = limit_ticks(clock.frequency);
  const uint32_t host_state = static_cast<uint32_t>(
      ReadNoFence(word_at(view, GARIM_FRAMES_OFFSET_HOST_STATE)));
  const bool starting = host_state == GARIM_HOST_STARTING;
  if (starting) {
    note_header(w, clock.now(clock.context), under_way, allowance_ticks);
  }
  // Any other value than starting or stopping reads as running: the
  // frames' stamps decide.
  if (host_state == GARIM_HOST_STOPPING) {
    // The host is leaving and still beats until its process ends: a proof
    // seen now begins no count.
    if (w.proof) {
      w.proof = false;
      w.proved = true;
    }
    TickResult result = no_fresh_frame(format, dst, w, clock.now(clock.context),
                                       allowance_ticks, under_way, false);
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
    const Try got = try_slot(view, p, format, dst, clock, limit, between_checks,
                             seam, stamp);
    // A consistent but stale slot is the answer, unless the host has
    // published since: then the second try takes the newer frame.
    if (got == Try::Stale &&
        (attempt == 1 || static_cast<uint32_t>(ReadAcquire(word_at(
                             view, GARIM_FRAMES_OFFSET_PUBLISHED))) == p)) {
      return no_fresh_frame(format, dst, w, clock.now(clock.context),
                            allowance_ticks, under_way, starting);
    }
    if (got == Try::Delivered) {
      s.has_last = true;
      s.last_stamp = stamp;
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
    // a buffer the consumer owns.
    fill_neutral(format, dst);
    return {Delivered::Nothing, true, served, false};
  }
  // The lapped reader: Neutral, whatever the allowance says, and the
  // section is kept.
  if (lapped) {
    fill_neutral(format, dst);
    return {Delivered::Neutral, true, served, false};
  }
  // A sequence that never matches under a published value that never
  // moves: a broken section, judged as one with no fresh frame.
  return no_fresh_frame(format, dst, w, now, allowance_ticks, under_way,
                        served);
}

Delivered absent_tick(WaitState &w, uint64_t under_way, const Clock &clock,
                      uint64_t allowance_ticks) noexcept {
  return placeholder_kind(w, clock.now(clock.context), allowance_ticks,
                          under_way);
}

} // namespace garim
