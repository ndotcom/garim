// SPDX-License-Identifier: GPL-3.0-or-later
//
// The filter's record in the readers table (ADR-0021, "Readers", and its
// amendments of 2026-12-02) over a byte array that stands for the table, a
// clock that is a number, and a seam before each increment: the claim, the
// count, the judgement of the host's beat, the let-go state, the clear, the
// token mixer, the header check and the slices of the frame wait.

#include "check.h"
#include "garim_transport.h"
#include "reader_record.h"

#include <windows.h>

#include <cstdio>
#include <cstring>

using namespace garim;

namespace {

constexpr uint64_t kTimeout = 1000; // ticks; the tests' clock counts ms
constexpr uint64_t kRun = 7;

// The table as the host lays it out (garim-vcam readers.rs init_table).
struct Table {
  alignas(8) uint8_t bytes[GARIM_READERS_SECTION_SIZE] = {};
  Table() {
    put(GARIM_READERS_OFFSET_MAGIC, GARIM_READERS_MAGIC);
    put(GARIM_READERS_OFFSET_LAYOUT_VERSION, GARIM_LAYOUT_VERSION);
    put(GARIM_READERS_OFFSET_HEADER_SIZE, GARIM_READERS_HEADER_SIZE);
    put(GARIM_READERS_OFFSET_RECORD_COUNT, GARIM_RECORD_COUNT);
    put(GARIM_READERS_OFFSET_RECORD_SIZE, GARIM_RECORD_SIZE);
  }
  void put(size_t offset, uint32_t value) {
    std::memcpy(bytes + offset, &value, sizeof(value));
  }
  uint32_t get(size_t offset) const {
    uint32_t value;
    std::memcpy(&value, bytes + offset, sizeof(value));
    return value;
  }
  static size_t record_at(uint32_t i) {
    return GARIM_READERS_HEADER_SIZE + i * GARIM_RECORD_SIZE;
  }
  uint32_t token(uint32_t i) const {
    return get(record_at(i) + GARIM_RECORD_OFFSET_TOKEN);
  }
  uint32_t heartbeat(uint32_t i) const {
    return get(record_at(i) + GARIM_RECORD_OFFSET_HEARTBEAT);
  }
  void set_token(uint32_t i, uint32_t value) {
    put(record_at(i) + GARIM_RECORD_OFFSET_TOKEN, value);
  }
  void beat() {
    put(GARIM_READERS_OFFSET_HOST_BEAT,
        get(GARIM_READERS_OFFSET_HOST_BEAT) + 1);
  }
  // The host frees record `i` (its token to 0).
  void free_record(uint32_t i) { set_token(i, 0); }
};

// Tokens 0x1001, 0x1002, ... in turn; a test may make the next one 0, or
// let another reader take a record while the token is made.
struct Tokens {
  uint32_t next = 0x1001;
  bool zero_next = false;
  Table *race_table = nullptr; // when set, record race_record is taken
  uint32_t race_record = 0;
  uint32_t between_calls = 0;
  void (*on_between)(Tokens &, uint32_t) = nullptr;

  static uint32_t make(void *self) {
    auto &t = *static_cast<Tokens *>(self);
    if (t.race_table != nullptr) {
      t.race_table->set_token(t.race_record, 0xBEEF);
      t.race_table = nullptr;
    }
    if (t.zero_next) {
      t.zero_next = false;
      return 0;
    }
    return t.next++;
  }
  static void between(void *self, uint32_t record) {
    auto &t = *static_cast<Tokens *>(self);
    ++t.between_calls;
    if (t.on_between != nullptr) {
      t.on_between(t, record);
    }
  }
  RecordHooks hooks() { return {make, between, this}; }
};

// One reader against `table`: its state, tokens and clock.
struct Reader {
  Table &table;
  Tokens tokens;
  RecordState state;
  uint64_t now = 100000;
  explicit Reader(Table &t) : table(t) {}
  StepResult open() {
    const RecordHooks hooks = tokens.hooks();
    return step_open(table.bytes, state, kRun, now, kTimeout, hooks);
  }
  StepResult reopened() {
    const RecordHooks hooks = tokens.hooks();
    return step_reopened(table.bytes, state, kRun, now, hooks);
  }
};

void a_streaming_filter_claims_one_record_and_counts_up() {
  Table table;
  Reader reader(table);
  const StepResult first = reader.open();
  CHECK(first.link == Link::Holding && first.set_wake);
  CHECK(reader.state.counted && reader.state.record == 0);
  CHECK(table.token(0) == reader.state.token && table.token(0) != 0);
  CHECK(table.heartbeat(0) == 0); // not touched by the claim
  for (uint32_t i = 1; i <= 5; ++i) {
    reader.now += 250;
    table.beat();
    CHECK(reader.open().link == Link::Holding);
    CHECK(table.heartbeat(0) == i);
  }
  for (uint32_t i = 1; i < GARIM_RECORD_COUNT; ++i) {
    CHECK(table.token(i) == 0);
  }
}

void the_claim_takes_the_first_free_record() {
  Table table;
  table.set_token(0, 0xAAAA);
  table.set_token(1, 0xBBBB);
  table.set_token(3, 0xCCCC);
  Reader reader(table);
  reader.open();
  CHECK(reader.state.counted && reader.state.record == 2);
  CHECK(table.token(2) == reader.state.token);
  CHECK(table.token(0) == 0xAAAA && table.token(1) == 0xBBBB &&
        table.token(3) == 0xCCCC);
}

// Another reader takes record 0 after this one began its claim: the swap on
// record 0 fails and the claim moves on to record 1.
void a_lost_compare_and_swap_moves_on() {
  Table table;
  Reader reader(table);
  reader.tokens.race_table = &table;
  reader.tokens.race_record = 0;
  const StepResult result = reader.open();
  CHECK(result.set_wake);
  CHECK(table.token(0) == 0xBEEF); // the other reader's, untouched
  CHECK(reader.state.counted && reader.state.record == 1);
  CHECK(table.token(1) == reader.state.token);
}

void fill_table(Table &table) {
  for (uint32_t i = 0; i < GARIM_RECORD_COUNT; ++i) {
    table.set_token(i, 0x5000 + i);
  }
}

void a_full_table_is_not_counted_and_tries_again() {
  Table table;
  fill_table(table);
  Reader reader(table);
  const StepResult full = reader.open();
  CHECK(full.link == Link::Holding && !full.set_wake);
  CHECK(!reader.state.counted);
  for (uint32_t i = 0; i < GARIM_RECORD_COUNT; ++i) {
    CHECK(table.token(i) == 0x5000 + i && table.heartbeat(i) == 0);
  }
  table.free_record(9);
  reader.now += 250;
  table.beat();
  const StepResult later = reader.open();
  CHECK(later.link == Link::Holding && later.set_wake);
  CHECK(reader.state.counted && reader.state.record == 9);
  CHECK(table.token(9) == reader.state.token);
}

// The host freed the record (the reader was blocked downstream past the
// host's timeout): the next step claims anew, with a new token, and asks
// for Wake. The claims-again half of ADR-0021's
// `a_killed_readers_record_is_freed_and_a_slow_reader_claims_again`.
void a_freed_record_is_claimed_anew_with_wake() {
  Table table;
  Reader reader(table);
  reader.open();
  const uint32_t first = reader.state.token;
  table.free_record(0);
  reader.now += 250;
  table.beat();
  const StepResult again = reader.open();
  CHECK(again.link == Link::Holding && again.set_wake);
  CHECK(reader.state.counted && reader.state.record == 0);
  CHECK(reader.state.token != first && table.token(0) == reader.state.token);
  CHECK(table.heartbeat(0) == 0); // claimed, not counted, on that step
}

void wake_is_asked_on_every_claim_and_every_reopen_and_not_on_a_plain_count() {
  Table table;
  Reader reader(table);
  CHECK(reader.open().set_wake); // claim
  reader.now += 250;
  table.beat();
  CHECK(!reader.open().set_wake); // plain count
  reader.now += 250;
  CHECK(!reader.open().set_wake); // plain count, beat still
  reader.now += kTimeout + 1;
  const StepResult gone = reader.open();
  CHECK(gone.link == Link::LetGo && !gone.set_wake);
  reader.now += 250;
  CHECK(reader.reopened().set_wake); // reopen, beat unchanged
  table.beat();
  reader.now += 250;
  CHECK(reader.reopened().set_wake); // reopen, beat moved
}

void a_still_beat_lets_go_after_more_than_the_timeout_and_keeps_the_record() {
  Table table;
  Reader reader(table);
  reader.open();
  const uint64_t claimed_at = reader.now;
  reader.now = claimed_at + kTimeout; // exactly the timeout: held
  CHECK(reader.open().link == Link::Holding);
  reader.now = claimed_at + kTimeout + 1; // one tick more: let go
  const StepResult gone = reader.open();
  CHECK(gone.link == Link::LetGo);
  CHECK(reader.state.counted && table.token(0) == reader.state.token);
  CHECK(reader.state.has_beat && reader.state.beat_seen == 0);
}

// Lets `reader` go on a still beat; returns the heartbeat then.
uint32_t let_go(Reader &reader) {
  reader.open();
  reader.now += kTimeout + 1;
  CHECK(reader.open().link == Link::LetGo);
  return reader.table.heartbeat(reader.state.record);
}

void a_reader_let_go_stays_let_go_while_the_beat_is_unchanged() {
  Table table;
  Reader reader(table);
  const uint32_t heartbeat = let_go(reader);
  for (int i = 0; i < 8; ++i) {
    reader.now += 250;
    const StepResult look = reader.reopened();
    CHECK(look.link == Link::LetGo && look.set_wake);
  }
  CHECK(table.heartbeat(0) == heartbeat); // nothing counted while let go
  CHECK(table.token(0) == reader.state.token);
}

void a_reader_let_go_holds_again_when_the_beat_differs_and_resumes_counting() {
  Table table;
  Reader reader(table);
  const uint32_t heartbeat = let_go(reader);
  const uint32_t token = reader.state.token;
  table.beat();
  reader.now += 250;
  const StepResult back = reader.reopened();
  CHECK(back.link == Link::Holding && back.set_wake);
  CHECK(reader.state.token == token && table.token(0) == token);
  CHECK(table.heartbeat(0) == heartbeat + 1); // counted on this step
}

void a_reader_let_go_whose_token_is_gone_claims_anew() {
  Table table;
  Reader reader(table);
  let_go(reader);
  const uint32_t token = reader.state.token;
  table.free_record(0);
  table.set_token(0, 0x7777); // another reader took it meanwhile
  table.beat();
  reader.now += 250;
  const StepResult back = reader.reopened();
  CHECK(back.link == Link::Holding && back.set_wake);
  CHECK(reader.state.counted && reader.state.record == 1);
  CHECK(reader.state.token != token && table.token(1) == reader.state.token);
  CHECK(table.token(0) == 0x7777);
}

// The pure half of "two readers free a dead host's table": each step of a
// let-go reader ends let go again while the beat stands, so neither holds
// anything between its steps, whatever order their steps take.
void two_readers_letting_go_at_different_times_hold_nothing_between_steps() {
  Table table;
  Reader a(table);
  Reader b(table);
  a.open();
  b.now = a.now + 400;
  b.open();
  // The host dies: its beat stands from here on.
  a.now += kTimeout + 1;
  CHECK(a.open().link == Link::LetGo);
  b.now = a.now + 120;
  CHECK(b.open().link == Link::Holding); // b's timeout began later
  b.now += 400;
  CHECK(b.open().link == Link::LetGo);
  for (int i = 0; i < 6; ++i) {
    a.now += 250;
    CHECK(a.reopened().link == Link::LetGo);
    b.now += 250;
    CHECK(b.reopened().link == Link::LetGo);
  }
}

void the_first_open_of_a_run_holds_at_most_the_timeout_on_a_dead_table() {
  Table table;
  table.put(GARIM_READERS_OFFSET_HOST_BEAT, 41); // a dead host's last beat
  Reader reader(table);
  const uint64_t opened_at = reader.now;
  CHECK(reader.open().link == Link::Holding);
  CHECK(reader.state.counted); // it claims, and asks for Wake
  for (uint64_t t = 250; t <= kTimeout; t += 250) {
    reader.now = opened_at + t;
    CHECK(reader.open().link == Link::Holding);
  }
  reader.now = opened_at + kTimeout + 1;
  CHECK(reader.open().link == Link::LetGo);
}

void clear_swaps_only_our_token_and_only_for_the_owning_run() {
  Table table;
  Reader reader(table);
  reader.open();
  const uint32_t token = reader.state.token;
  clear(table.bytes, reader.state, kRun + 1); // another run: no write
  CHECK(table.token(0) == token);
  reader.state = RecordState{};
  reader.open();
  table.free_record(0);
  table.set_token(0, 0x9999); // the host freed it and another took it
  clear(table.bytes, reader.state, kRun);
  CHECK(table.token(0) == 0x9999);
  CHECK(!reader.state.counted);
  Reader other(table);
  other.open();
  CHECK(other.state.record == 1);
  clear(table.bytes, other.state, kRun);
  CHECK(table.token(1) == 0 && !other.state.counted);
}

void a_reader_let_go_that_is_cleared_writes_nothing() {
  Table table;
  Reader reader(table);
  let_go(reader);
  Table before = table;
  clear(nullptr, reader.state, kRun); // let go: the table is not open
  CHECK(std::memcmp(before.bytes, table.bytes, sizeof(table.bytes)) == 0);
  CHECK(!reader.state.counted);
}

void an_uncounted_reader_lets_go_and_claims_when_the_beat_moves() {
  Table table;
  fill_table(table);
  Reader reader(table);
  reader.open();
  reader.now += kTimeout + 1;
  CHECK(reader.open().link == Link::LetGo && !reader.state.counted);
  reader.now += 250;
  CHECK(reader.reopened().link == Link::LetGo);
  table.free_record(4);
  table.beat();
  reader.now += 250;
  const StepResult back = reader.reopened();
  CHECK(back.link == Link::Holding && back.set_wake);
  CHECK(reader.state.counted && reader.state.record == 4);
}

void a_full_table_on_the_first_open_holds_for_the_timeout() {
  Table table;
  fill_table(table);
  Reader reader(table);
  const uint64_t opened_at = reader.now;
  reader.open();
  reader.now = opened_at + kTimeout;
  CHECK(reader.open().link == Link::Holding);
  reader.now = opened_at + kTimeout + 1;
  CHECK(reader.open().link == Link::LetGo);
}

void a_reader_held_again_after_a_reopen_stays_held_for_the_timeout() {
  Table table;
  Reader reader(table);
  let_go(reader);
  table.beat();
  reader.now += 250;
  const uint64_t back_at = reader.now;
  CHECK(reader.reopened().link == Link::Holding);
  reader.now = back_at + kTimeout;
  CHECK(reader.open().link == Link::Holding);
  reader.now = back_at + kTimeout + 1;
  CHECK(reader.open().link == Link::LetGo);
}

// The reader's own thread stood still (a consumer blocked downstream) while
// the host beat on: the first step after the stall finds the beat moved and
// stays held, though its clock jumped past the timeout.
void a_reader_that_stalled_and_finds_a_moved_beat_stays_held() {
  Table table;
  Reader reader(table);
  reader.open();
  for (int i = 0; i < 12; ++i) {
    table.beat();
  }
  reader.now += 3000;
  CHECK(reader.open().link == Link::Holding);
}

// The beat a step reports as changed is a proof that the host lives
// (ADR-0021, "Freshness": a resting host's beat is proof of a start). The
// first value a record state sees is no change: a dead host's table has one.
void the_first_beat_seen_is_not_a_change() {
  Table table;
  table.put(GARIM_READERS_OFFSET_HOST_BEAT, 41);
  Reader reader(table);
  const StepResult first = reader.open();
  CHECK(first.link == Link::Holding && !first.beat_changed);
  reader.now += 250;
  CHECK(!reader.open().beat_changed);
}

void a_changed_beat_is_reported() {
  Table table;
  Reader reader(table);
  reader.open();
  table.beat();
  reader.now += 33;
  const StepResult changed = reader.open();
  CHECK(changed.link == Link::Holding && changed.beat_changed);
  reader.now += 33;
  CHECK(!reader.open().beat_changed); // reported once per change
}

// The record half: a reopen that holds again is a change; one that stays
// let go is none.
void a_reopen_on_a_changed_beat_is_a_proof_but_no_new_first_look() {
  Table table;
  Reader reader(table);
  reader.open();
  reader.now += kTimeout + 1;
  const StepResult gone = reader.open();
  CHECK(gone.link == Link::LetGo && !gone.beat_changed);
  reader.now += 250;
  const StepResult still = reader.reopened();
  CHECK(still.link == Link::LetGo && !still.beat_changed);
  table.beat();
  reader.now += 250;
  const StepResult back = reader.reopened();
  CHECK(back.link == Link::Holding && back.beat_changed);
}

// The host frees `record` and another reader claims it, between this
// reader's read of its token and its increment.
Table *g_race_table = nullptr;
void free_and_take(Tokens &, uint32_t record) {
  g_race_table->free_record(record);
  g_race_table->set_token(record, 0x3333);
}

// Scripted sequences, every byte compared: only a claimed token word, a
// cleared token word and the heartbeat word of a record just read as ours
// ever change; the host's own words (header, beat) and other records never.
void only_the_three_kinds_of_word_are_ever_written() {
  Table table;
  table.set_token(0, 0x1111);
  table.set_token(2, 0x2222);
  Reader reader(table);
  Table before = table;
  reader.open(); // claims record 1
  for (size_t at = 0; at < sizeof(table.bytes); ++at) {
    const bool token_1 =
        at >= Table::record_at(1) &&
        at < Table::record_at(1) + GARIM_RECORD_OFFSET_HEARTBEAT;
    if (!token_1 && before.bytes[at] != table.bytes[at]) {
      std::printf("  claim wrote byte %zu\n", at);
      CHECK(false);
    }
  }
  // The freed-and-reclaimed race: after the token is read as ours the host
  // frees the record and another reader claims it; the increment lands in
  // that record's heartbeat word and nowhere else.
  g_race_table = &table;
  reader.tokens.on_between = free_and_take;
  before = table;
  reader.now += 250;
  reader.open();
  for (size_t at = 0; at < sizeof(table.bytes); ++at) {
    const size_t record = Table::record_at(1);
    const bool allowed = at >= record && at < record + GARIM_RECORD_SIZE;
    if (!allowed && before.bytes[at] != table.bytes[at]) {
      std::printf("  count wrote byte %zu\n", at);
      CHECK(false);
    }
  }
  CHECK(table.token(1) == 0x3333);
  CHECK(table.heartbeat(1) == before.heartbeat(1) + 1);
  CHECK(reader.tokens.between_calls == 1);
  // Its token gone, the reader claims anew at the next step (record 3) and
  // clears that one at the end; record 1 stays the other reader's.
  reader.tokens.on_between = nullptr;
  reader.now += 250;
  reader.open();
  CHECK(reader.state.record == 3);
  clear(table.bytes, reader.state, kRun);
  CHECK(table.token(3) == 0 && table.token(1) == 0x3333);
  CHECK(table.token(0) == 0x1111 && table.token(2) == 0x2222);
  CHECK(table.get(GARIM_READERS_OFFSET_MAGIC) == GARIM_READERS_MAGIC);
  CHECK(table.get(GARIM_READERS_OFFSET_HOST_BEAT) == 0);
}

void swapped_pid_and_tid_give_different_tokens() {
  CHECK(mix_token(123456789, 100, 200, 1) != mix_token(123456789, 200, 100, 1));
  CHECK(mix_token(123456789, 100, 200, 1) == mix_token(123456789, 100, 200, 1));
}

void tokens_differ_across_the_counter() {
  uint32_t seen[64];
  for (uint32_t i = 0; i < 64; ++i) {
    seen[i] = mix_token(5, 6, 7, i);
    for (uint32_t j = 0; j < i; ++j) {
      CHECK(seen[j] != seen[i]);
    }
  }
}

// A mixer whose fold gives 0 is replaced by 1; the step also refuses a 0
// token from its source.
void a_token_is_never_zero() {
  for (uint32_t i = 0; i < 100000; ++i) {
    if (mix_token(i, i * 3u, i * 7u, i) == 0) {
      std::printf("  input %u gave 0\n", i);
      CHECK(false);
      break;
    }
  }
  Table table;
  Reader reader(table);
  reader.tokens.zero_next = true;
  reader.open();
  CHECK(reader.state.counted && reader.state.token != 0);
  CHECK(table.token(0) == reader.state.token);
}

void readers_of_another_layout_is_refused() {
  Table table;
  CHECK(readers_header_ok(table.bytes, sizeof(table.bytes)));
  CHECK(!readers_header_ok(table.bytes, GARIM_READERS_SECTION_SIZE - 1));
  CHECK(!readers_header_ok(table.bytes, GARIM_READERS_HEADER_SIZE));
  CHECK(!readers_header_ok(nullptr, sizeof(table.bytes)));
  const struct {
    size_t offset;
    uint32_t value;
  } faults[] = {
      {GARIM_READERS_OFFSET_MAGIC, 0},
      {GARIM_READERS_OFFSET_MAGIC, GARIM_FRAMES_MAGIC},
      {GARIM_READERS_OFFSET_LAYOUT_VERSION, 1}, // version 1's table
      {GARIM_READERS_OFFSET_LAYOUT_VERSION, GARIM_LAYOUT_VERSION + 1},
      {GARIM_READERS_OFFSET_HEADER_SIZE, GARIM_READERS_HEADER_SIZE + 4},
      {GARIM_READERS_OFFSET_RECORD_COUNT, GARIM_RECORD_COUNT + 1},
      {GARIM_READERS_OFFSET_RECORD_SIZE, GARIM_RECORD_SIZE * 2},
  };
  for (const auto &fault : faults) {
    Table damaged;
    damaged.put(fault.offset, fault.value);
    CHECK(!readers_header_ok(damaged.bytes, sizeof(damaged.bytes)));
  }
  // The beat and the reserved words are not identity.
  Table other;
  other.put(GARIM_READERS_OFFSET_HOST_BEAT, 0xFFFFFFFF);
  other.put(GARIM_READERS_OFFSET_RESERVED, 5);
  CHECK(readers_header_ok(other.bytes, sizeof(other.bytes)));
}

void ms_to_ticks_for_common_frequencies() {
  CHECK(ms_to_ticks(10000000, 1000) == 10000000);
  CHECK(ms_to_ticks(10000000, 250) == 2500000);
  CHECK(ms_to_ticks(24000000, 250) == 6000000);
  CHECK(ms_to_ticks(3579545, 1000) == 3579545);
  CHECK(ms_to_ticks(1000, 250) == 250);
}

// Walks a wait for one frame interval with `slice`, the timer firing on
// time: the number of slices that beat, and the longest gap between wakes.
struct Walk {
  int beats = 0;
  int64_t longest = 0;
  int64_t ended = 0;
};
Walk walk(int64_t interval, int64_t slice) {
  Walk w;
  int64_t now = 0;
  for (int guard = 0; guard < 1000; ++guard) {
    const SliceStep step = next_slice(now, interval, slice);
    w.longest = step.due - now > w.longest ? step.due - now : w.longest;
    now = step.due;
    if (step.last) {
      break;
    }
    ++w.beats;
  }
  w.ended = now;
  return w;
}

void a_one_second_interval_wakes_at_least_every_quarter_second() {
  const Walk w = walk(1000, 250);
  CHECK(w.beats == 3 && w.longest <= 250 && w.ended == 1000);
  const Walk odd = walk(999, 250);
  CHECK(odd.beats == 3 && odd.longest <= 250 && odd.ended == 999);
}

void a_33_ms_interval_has_one_slice_and_no_slice_beat() {
  const Walk w = walk(33, 250);
  CHECK(w.beats == 0 && w.ended == 33);
  const Walk edge = walk(250, 250);
  CHECK(edge.beats == 0 && edge.ended == 250);
}

void the_last_slice_ends_at_the_deadline() {
  const SliceStep step = next_slice(800, 1000, 250);
  CHECK(step.last && step.due == 1000);
  const SliceStep earlier = next_slice(700, 1000, 250);
  CHECK(!earlier.last && earlier.due == 950);
}

void a_deadline_already_passed_is_the_last_slice_with_no_wait() {
  const SliceStep late = next_slice(1200, 1000, 250);
  CHECK(late.last && late.due == 1000 && late.due - 1200 <= 0);
  const SliceStep now = next_slice(1000, 1000, 250);
  CHECK(now.last && now.due == 1000);
}

} // namespace

int main() {
  RUN(a_streaming_filter_claims_one_record_and_counts_up);
  RUN(the_claim_takes_the_first_free_record);
  RUN(a_lost_compare_and_swap_moves_on);
  RUN(a_full_table_is_not_counted_and_tries_again);
  RUN(a_freed_record_is_claimed_anew_with_wake);
  RUN(wake_is_asked_on_every_claim_and_every_reopen_and_not_on_a_plain_count);
  RUN(a_still_beat_lets_go_after_more_than_the_timeout_and_keeps_the_record);
  RUN(a_reader_let_go_stays_let_go_while_the_beat_is_unchanged);
  RUN(a_reader_let_go_holds_again_when_the_beat_differs_and_resumes_counting);
  RUN(a_reader_let_go_whose_token_is_gone_claims_anew);
  RUN(two_readers_letting_go_at_different_times_hold_nothing_between_steps);
  RUN(the_first_open_of_a_run_holds_at_most_the_timeout_on_a_dead_table);
  RUN(clear_swaps_only_our_token_and_only_for_the_owning_run);
  RUN(a_reader_let_go_that_is_cleared_writes_nothing);
  RUN(an_uncounted_reader_lets_go_and_claims_when_the_beat_moves);
  RUN(a_full_table_on_the_first_open_holds_for_the_timeout);
  RUN(a_reader_held_again_after_a_reopen_stays_held_for_the_timeout);
  RUN(a_reader_that_stalled_and_finds_a_moved_beat_stays_held);
  RUN(the_first_beat_seen_is_not_a_change);
  RUN(a_changed_beat_is_reported);
  RUN(a_reopen_on_a_changed_beat_is_a_proof_but_no_new_first_look);
  RUN(only_the_three_kinds_of_word_are_ever_written);
  RUN(swapped_pid_and_tid_give_different_tokens);
  RUN(tokens_differ_across_the_counter);
  RUN(a_token_is_never_zero);
  RUN(readers_of_another_layout_is_refused);
  RUN(ms_to_ticks_for_common_frequencies);
  RUN(a_one_second_interval_wakes_at_least_every_quarter_second);
  RUN(a_33_ms_interval_has_one_slice_and_no_slice_beat);
  RUN(the_last_slice_ends_at_the_deadline);
  RUN(a_deadline_already_passed_is_the_last_slice_with_no_wait);
  return TEST_EXIT_CODE();
}
