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

// Neutral while a start seen in this run is inside its allowance; once the
// allowance has ended the run never chooses Neutral this way again, even if
// the header still says "starting" or a new section does. The current host
// state is not looked at: a host seen starting that dies inside the
// allowance gives Neutral until the allowance ends.
Delivered placeholder_kind(ReaderState &s, uint64_t now,
                           uint64_t allowance_ticks) noexcept {
  if (s.saw_starting && !s.allowance_over &&
      now - s.starting_since < allowance_ticks) {
    return Delivered::Neutral;
  }
  if (s.saw_starting) {
    s.allowance_over = true;
  }
  return Delivered::NotRunning;
}

TickResult no_fresh_frame(Format format, uint8_t *dst, ReaderState &s,
                          uint64_t now, uint64_t allowance_ticks) noexcept {
  fill_neutral(format, dst);
  return {placeholder_kind(s, now, allowance_ticks), false};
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

TickResult read_tick(const uint8_t *view, Format format, uint8_t *dst,
                     ReaderState &s, const Clock &clock,
                     uint64_t allowance_ticks, void (*between_checks)(void *),
                     void *seam) noexcept {
  const uint64_t limit = limit_ticks(clock.frequency);
  const uint32_t host_state = static_cast<uint32_t>(
      ReadNoFence(word_at(view, GARIM_FRAMES_OFFSET_HOST_STATE)));
  if (host_state == GARIM_HOST_STARTING && !s.saw_starting) {
    s.saw_starting = true;
    s.starting_since = clock.now(clock.context);
  }
  // Any other value than starting or stopping reads as running: the
  // frames' stamps decide.
  if (host_state == GARIM_HOST_STOPPING) {
    return no_fresh_frame(format, dst, s, clock.now(clock.context),
                          allowance_ticks);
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
      return no_fresh_frame(format, dst, s, clock.now(clock.context),
                            allowance_ticks);
    }
    if (got == Try::Delivered) {
      s.has_last = true;
      s.last_stamp = stamp;
      return {Delivered::HostFrame, true};
    }
  }
  // Both tries failed. `dst` may hold a torn conversion and is never
  // delivered as it is.
  const uint64_t now = clock.now(clock.context);
  if (s.has_last && is_fresh(s.last_stamp, now, limit)) {
    // Not delivered; neutral all the same, so the torn bytes do not stay in
    // a buffer the consumer owns.
    fill_neutral(format, dst);
    return {Delivered::Nothing, true};
  }
  // A published value that moves proves a running host that lapped this
  // reader: Neutral, whatever the allowance says, and the section is kept.
  if (moved || (had_previous && first != previous)) {
    fill_neutral(format, dst);
    return {Delivered::Neutral, true};
  }
  // A sequence that never matches under a published value that never
  // moves: a broken section, judged as one with no fresh frame.
  return no_fresh_frame(format, dst, s, now, allowance_ticks);
}

Delivered absent_tick(ReaderState &s, const Clock &clock,
                      uint64_t allowance_ticks) noexcept {
  return placeholder_kind(s, clock.now(clock.context), allowance_ticks);
}

} // namespace garim
