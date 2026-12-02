// SPDX-License-Identifier: GPL-3.0-or-later

#include "reader_record.h"

#include "garim_transport.h"

#include <windows.h>

namespace garim {

namespace {

volatile LONG *word(uint8_t *table, size_t offset) noexcept {
  return reinterpret_cast<volatile LONG *>(table + offset);
}

const volatile LONG *word(const uint8_t *table, size_t offset) noexcept {
  return reinterpret_cast<const volatile LONG *>(table + offset);
}

size_t token_at(uint32_t record) noexcept {
  return GARIM_READERS_HEADER_SIZE + size_t{record} * GARIM_RECORD_SIZE +
         GARIM_RECORD_OFFSET_TOKEN;
}

size_t heartbeat_at(uint32_t record) noexcept {
  return GARIM_READERS_HEADER_SIZE + size_t{record} * GARIM_RECORD_SIZE +
         GARIM_RECORD_OFFSET_HEARTBEAT;
}

uint32_t load_acquire(const uint8_t *table, size_t offset) noexcept {
  return static_cast<uint32_t>(ReadAcquire(word(table, offset)));
}

// A change of the beat, or none seen yet, is remembered with `now`. True
// for a change only: the first value seen is none.
bool look_at_beat(const uint8_t *table, RecordState &s, uint64_t now) noexcept {
  const uint32_t beat = load_acquire(table, GARIM_READERS_OFFSET_HOST_BEAT);
  if (s.has_beat && beat == s.beat_seen) {
    return false;
  }
  const bool changed = s.has_beat;
  s.has_beat = true;
  s.beat_seen = beat;
  s.beat_changed_at = now;
  return changed;
}

// The first free record from 0, by compare-and-swap of 0 to a new token; a
// swap that finds the word taken writes nothing and moves on. True when a
// record was claimed.
bool claim(uint8_t *table, RecordState &s, uint64_t run,
           const RecordHooks &hooks) noexcept {
  uint32_t token = hooks.make_token(hooks.context);
  if (token == 0) {
    token = 1;
  }
  for (uint32_t i = 0; i < GARIM_RECORD_COUNT; ++i) {
    if (InterlockedCompareExchange(word(table, token_at(i)),
                                   static_cast<LONG>(token), 0) == 0) {
      s.counted = true;
      s.record = i;
      s.token = token;
      s.run = run;
      return true;
    }
  }
  s.counted = false;
  s.token = 0;
  return false;
}

// Counts if the record still holds our token, else claims anew. True when
// it claimed.
bool count_or_claim(uint8_t *table, RecordState &s, uint64_t run,
                    const RecordHooks &hooks) noexcept {
  if (s.counted) {
    if (load_acquire(table, token_at(s.record)) == s.token) {
      if (hooks.between != nullptr) {
        hooks.between(hooks.context, s.record);
      }
      InterlockedIncrement(word(table, heartbeat_at(s.record)));
      return false;
    }
    s.counted = false; // the host freed it
  }
  return claim(table, s, run, hooks);
}

} // namespace

StepResult step_open(uint8_t *table, RecordState &s, uint64_t run, uint64_t now,
                     uint64_t timeout_ticks,
                     const RecordHooks &hooks) noexcept {
  const bool changed = look_at_beat(table, s, now);
  const bool claimed = count_or_claim(table, s, run, hooks);
  const bool still = now - s.beat_changed_at > timeout_ticks;
  return {still ? Link::LetGo : Link::Holding, claimed, changed};
}

StepResult step_reopened(uint8_t *table, RecordState &s, uint64_t run,
                         uint64_t now, const RecordHooks &hooks) noexcept {
  const uint32_t beat = load_acquire(table, GARIM_READERS_OFFSET_HOST_BEAT);
  if (s.has_beat && beat == s.beat_seen) {
    return {Link::LetGo, true, false};
  }
  look_at_beat(table, s, now);
  count_or_claim(table, s, run, hooks);
  // Let go, the record state remembers a beat, and this one differs.
  return {Link::Holding, true, true};
}

void clear(uint8_t *table, RecordState &s, uint64_t run) noexcept {
  if (table != nullptr && s.counted && s.run == run) {
    InterlockedCompareExchange(word(table, token_at(s.record)), 0,
                               static_cast<LONG>(s.token));
  }
  s.counted = false;
  s.token = 0;
}

uint32_t mix_token(uint64_t qpc, uint32_t pid, uint32_t tid,
                   uint32_t counter) noexcept {
  // The output function of splitmix's next() (Sebastiano Vigna,
  // https://prng.di.unimi.it/splitmix.c, dedicated to the public domain;
  // THIRD_PARTY.md): its two xor-shift-multiply steps with their constants
  // and the final xor-shift. Its state increment is not taken.
  const auto mix = [](uint64_t z) {
    z = (z ^ (z >> 30)) * 0xbf58476d1ce4e5b9ull;
    z = (z ^ (z >> 27)) * 0x94d049bb133111ebull;
    return z ^ (z >> 31);
  };
  uint64_t h = mix(qpc);
  h = mix(h ^ pid);
  h = mix(h ^ tid);
  h = mix(h ^ counter);
  const auto token = static_cast<uint32_t>(h ^ (h >> 32));
  return token == 0 ? 1 : token;
}

bool readers_header_ok(const uint8_t *bytes, size_t len) noexcept {
  if (bytes == nullptr || len < GARIM_READERS_SECTION_SIZE) {
    return false;
  }
  const struct {
    size_t offset;
    uint32_t value;
  } identity[] = {
      {GARIM_READERS_OFFSET_MAGIC, GARIM_READERS_MAGIC},
      {GARIM_READERS_OFFSET_LAYOUT_VERSION, GARIM_LAYOUT_VERSION},
      {GARIM_READERS_OFFSET_HEADER_SIZE, GARIM_READERS_HEADER_SIZE},
      {GARIM_READERS_OFFSET_RECORD_COUNT, GARIM_RECORD_COUNT},
      {GARIM_READERS_OFFSET_RECORD_SIZE, GARIM_RECORD_SIZE},
  };
  // The host stores the magic last (garim-vcam readers.rs, init_table), so
  // it is read first with acquire semantics: a magic that matches means the
  // other identity words, read after it, are the ones stored before it. A
  // header being rewritten can only be refused here, never accepted torn.
  if (static_cast<uint32_t>(ReadAcquire(word(bytes, identity[0].offset))) !=
      identity[0].value) {
    return false;
  }
  for (const auto &field : identity) {
    if (static_cast<uint32_t>(ReadNoFence(word(bytes, field.offset))) !=
        field.value) {
      return false;
    }
  }
  return true;
}

uint64_t ms_to_ticks(uint64_t frequency, uint64_t ms) noexcept {
  return frequency / 1000 * ms + frequency % 1000 * ms / 1000;
}

SliceStep next_slice(int64_t now, int64_t deadline, int64_t slice) noexcept {
  if (deadline - now <= slice) {
    return {deadline, true};
  }
  return {now + slice, false};
}

} // namespace garim
