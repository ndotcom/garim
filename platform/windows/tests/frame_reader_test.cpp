// SPDX-License-Identifier: GPL-3.0-or-later
//
// One tick of the filter's read (ADR-0021, "Consistency" and "Freshness";
// ADR-0012 rule 1 for the placeholder's kind) over a section in memory,
// with a clock the test steps and a writer the test runs between the two
// sequence checks.
//
// The two mandatory failure modes (privacy-invariants.md): "returns
// nothing" is a section with nothing published
// (an_unpublished_section_reads_as_stale, and frame_source_test's absent
// name); "errors or times out" is a frame that ages out
// (a_frame_older_than_the_limit_gives_the_placeholder,
// ticks_that_keep_failing_give_the_placeholder_within_the_limit). Each gives
// the placeholder, never a real frame past its life.

#include "check.h"
#include "convert.h"
#include "frame_reader.h"
#include "garim_transport.h"
#include "section_check.h"
#include "test_section.h"

#include <vector>

using namespace garim;
using garim::test::write_frame;

namespace {

constexpr uint64_t kFrequency = 1000000; // a 1 MHz counter: ticks are us
constexpr uint64_t kAllowance = 5000000; // 5 s
const uint64_t kLimit = limit_ticks(kFrequency);
// A step more than this after the run's last one is a gap (the beat
// timeout, as FrameSource passes it).
constexpr uint64_t kGap = kFrequency / 1000 * GARIM_HOST_BEAT_TIMEOUT_MS;
// How far apart the streaming thread's steps are at most while nothing
// holds it (the beat period).
constexpr uint64_t kStep = kFrequency / 1000 * GARIM_HOST_BEAT_PERIOD_MS;

struct Rig {
  test::FakeSection fake;
  uint8_t *view = fake.bytes();
  uint64_t now = 1000000000;
  Clock clock{read_clock, this, kFrequency};
  ReaderState state;
  WaitState wait;
  uint64_t word = 0; // the process's "start under way" word
  uint32_t published = 0;
  std::vector<uint8_t> dst =
      std::vector<uint8_t>(info(Format::I420).image_size, 0xA5);

  explicit Rig(uint32_t host_state = GARIM_HOST_RUNNING) {
    test::write_header(view, host_state);
  }
  static uint64_t read_clock(void *rig) { return static_cast<Rig *>(rig)->now; }

  void publish(uint64_t stamp, uint16_t index) {
    published = write_frame(view, published, stamp, index);
  }
  TickResult tick(void (*seam)(void *) = nullptr) {
    return read_tick(view, Format::I420, dst.data(), state, wait, word, clock,
                     kAllowance, kGap, seam, this);
  }
  // A tick with no trusted view (or a paused filter); `no_section`: the
  // frames name did not exist.
  Delivered absent(bool no_section = false) {
    return absent_tick(wait, word, clock, kAllowance, kGap, no_section);
  }
  // The clock moved to `to` with the streaming thread stepping at least
  // every beat period on the way, as beat() does between ticks: no gap.
  void walk_to(uint64_t to) {
    while (now + kStep < to) {
      now += kStep;
      note_step(wait, now, kGap);
    }
    now = to;
  }
  // The run's own start at `at`, as the decision stamps the word.
  void start_own(uint64_t at) {
    word = at;
    begin_own_start(wait, at);
  }
  size_t slot() const { return test::slot_offset(published); }
  void break_sequence() {
    test::store32(view, slot() + GARIM_SLOT_OFFSET_SEQUENCE, published + 5);
  }
  // The newest frame as the reader should deliver it.
  std::vector<uint8_t> expected() const {
    std::vector<uint8_t> out(info(Format::I420).image_size);
    convert_bgra(Format::I420, view + slot() + GARIM_SLOT_HEADER_SIZE,
                 out.data());
    return out;
  }
  bool dst_is_neutral() const {
    std::vector<uint8_t> neutral(dst.size());
    fill_neutral(Format::I420, neutral.data());
    return dst == neutral;
  }
  // The writer laps the reader: three frames, so the slot being read is
  // written again and the published value moves.
  static void lap(void *self) {
    auto *rig = static_cast<Rig *>(self);
    for (int i = 0; i < 3; ++i) {
      rig->publish(rig->now, 7);
    }
  }
};

bool is_placeholder(const TickResult &r) {
  return (r.delivered == Delivered::Neutral ||
          r.delivered == Delivered::NotRunning) &&
         !r.keep_open;
}

void a_published_fresh_frame_is_delivered_converted() {
  Rig rig;
  rig.publish(rig.now - 10, 5);
  const TickResult r = rig.tick();
  CHECK(r.delivered == Delivered::HostFrame && r.keep_open);
  CHECK(rig.dst == rig.expected());
}

void a_slot_being_written_when_the_copy_starts_is_not_delivered() {
  Rig rig;
  rig.publish(rig.now, 5);
  rig.break_sequence(); // odd: the writer is in the slot
  const TickResult r = rig.tick();
  CHECK(r.delivered != Delivered::HostFrame &&
        r.delivered != Delivered::Nothing);
  CHECK(rig.dst_is_neutral());
}

void a_frame_changed_during_the_copy_is_not_delivered() {
  Rig rig;
  rig.publish(rig.now, 5);
  const TickResult r =
      rig.tick([](void *self) { static_cast<Rig *>(self)->break_sequence(); });
  CHECK(r.delivered != Delivered::HostFrame);
  CHECK(rig.dst_is_neutral());
}

void a_tick_whose_two_tries_fail_delivers_nothing() {
  Rig rig;
  rig.publish(rig.now, 5);
  CHECK(rig.tick().delivered == Delivered::HostFrame);
  rig.now += 33000;
  rig.break_sequence();
  const TickResult r = rig.tick();
  CHECK(r.delivered == Delivered::Nothing && r.keep_open);
  // Not delivered, but the torn bytes do not stay in the consumer's buffer.
  CHECK(rig.dst_is_neutral());
}

// The last frame delivered was at age limit - 1; the next tick, at its
// limit, cannot read a consistent frame: the placeholder, not nothing.
void ticks_that_keep_failing_give_the_placeholder_within_the_limit() {
  Rig rig;
  const uint64_t stamp = rig.now;
  rig.publish(stamp, 5);
  rig.now = stamp + kLimit - 1;
  CHECK(rig.tick().delivered == Delivered::HostFrame);
  rig.break_sequence();
  rig.now = stamp + kLimit;
  const TickResult r = rig.tick();
  CHECK(r.delivered != Delivered::Nothing &&
        r.delivered != Delivered::HostFrame);
  CHECK(rig.dst_is_neutral());
}

void a_reader_always_lapped_gets_neutral_not_not_running() {
  Rig rig(GARIM_HOST_STARTING);
  rig.publish(rig.now, 5);
  rig.tick(); // sees "starting"
  test::set_state(rig.view, GARIM_HOST_RUNNING);
  rig.walk_to(rig.now + kAllowance);
  CHECK(rig.absent() == Delivered::NotRunning); // the allowance is over
  for (int i = 0; i < 20; ++i) {
    rig.now += 33000;
    const TickResult r = rig.tick(Rig::lap);
    CHECK(r.delivered == Delivered::Neutral && r.keep_open);
  }
}

void a_frame_older_than_the_limit_gives_the_placeholder() {
  Rig rig;
  rig.publish(rig.now - kLimit, 5);
  const TickResult r = rig.tick();
  CHECK(r.delivered == Delivered::NotRunning && !r.keep_open);
  CHECK(rig.dst_is_neutral());
}

void a_frame_that_goes_stale_during_the_copy_is_not_delivered() {
  Rig rig;
  rig.publish(rig.now - kLimit + 1, 5);
  const TickResult r =
      rig.tick([](void *self) { static_cast<Rig *>(self)->now += 1; });
  CHECK(is_placeholder(r));
  CHECK(rig.dst_is_neutral());
}

void an_unpublished_section_reads_as_stale() {
  Rig rig;
  const TickResult r = rig.tick();
  CHECK(r.delivered == Delivered::NotRunning && !r.keep_open);
  CHECK(rig.dst_is_neutral());
}

void a_stopping_host_gives_the_placeholder_at_once() {
  Rig rig;
  rig.publish(rig.now, 5);
  test::set_state(rig.view, GARIM_HOST_STOPPING);
  const TickResult r = rig.tick();
  CHECK(r.delivered == Delivered::NotRunning && !r.keep_open);
  CHECK(rig.dst_is_neutral());
}

// The reader leaves the neutral frame for either kind: the picture is drawn
// by FrameSource once the tick's kind is final.
void neutral_while_starting_then_not_running_after_the_allowance() {
  Rig rig(GARIM_HOST_STARTING);
  TickResult r = rig.tick();
  CHECK(r.delivered == Delivered::Neutral && !r.keep_open);
  CHECK(rig.dst_is_neutral());
  rig.walk_to(rig.now + kAllowance - 1);
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.now += 1;
  r = rig.tick();
  CHECK(r.delivered == Delivered::NotRunning);
  CHECK(rig.dst_is_neutral());
}

// A header that says "starting" and stays (a host frozen while starting)
// gives one sign, at its first appearance; a tick whose section could not be
// read (refused, not mapped) does not clear the bit, and neither does a
// section reopened under the same name.
void starting_held_for_ever_gives_not_running_after_the_allowance_across_reopens() {
  Rig rig(GARIM_HOST_STARTING);
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.walk_to(rig.now + kGap);
  CHECK(rig.absent() == Delivered::Neutral);
  rig.walk_to(rig.now + kAllowance);
  CHECK(rig.tick().delivered == Delivered::NotRunning);
  Rig again(GARIM_HOST_STARTING);
  again.now = rig.now;
  again.state = rig.state;
  again.wait = rig.wait;
  CHECK(again.tick().delivered == Delivered::NotRunning);
  again.now += 1;
  CHECK(again.absent() == Delivered::NotRunning);
}

// The twin: a tick that found no frames section under the name clears the
// bit, so the next "starting" is a new start of the host's loop.
void a_starting_header_after_the_section_was_gone_counts_anew() {
  Rig rig(GARIM_HOST_STARTING);
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.walk_to(rig.now + kGap);
  CHECK(rig.absent(true) == Delivered::Neutral);
  CHECK(!rig.wait.starting);
  rig.walk_to(rig.now + kAllowance);
  const uint64_t seen = rig.now;
  CHECK(rig.tick().delivered == Delivered::Neutral);
  CHECK(rig.wait.sign == seen);
  rig.walk_to(seen + kAllowance);
  CHECK(rig.tick().delivered == Delivered::NotRunning);
}

void a_starting_header_that_went_and_came_back_counts_anew() {
  Rig rig(GARIM_HOST_STARTING);
  const uint64_t t = rig.now;
  CHECK(rig.tick().delivered == Delivered::Neutral);
  test::set_state(rig.view, GARIM_HOST_RUNNING);
  rig.walk_to(t + kGap);
  CHECK(rig.tick().delivered == Delivered::Neutral); // no frame yet
  CHECK(!rig.wait.starting);
  test::set_state(rig.view, GARIM_HOST_STARTING);
  rig.walk_to(t + 4 * kGap);
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.walk_to(t + kAllowance);
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.walk_to(t + 4 * kGap + kAllowance - 1);
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.now += 1;
  CHECK(rig.tick().delivered == Delivered::NotRunning);
}

// "Stopping" alone does not decide the kind: a camera change writes it as a
// quit does.
void a_stopping_header_inside_the_allowance_of_a_host_frame_is_neutral() {
  Rig rig;
  const uint64_t t = rig.now;
  rig.publish(t, 5);
  CHECK(rig.tick().delivered == Delivered::HostFrame);
  test::set_state(rig.view, GARIM_HOST_STOPPING);
  rig.now += 33333;
  const TickResult r = rig.tick();
  CHECK(r.delivered == Delivered::Neutral && r.stopping && !r.keep_open);
  CHECK(rig.dst_is_neutral());
  rig.walk_to(t + kAllowance - 1);
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.now += 1;
  CHECK(rig.tick().delivered == Delivered::NotRunning);
}

void a_run_fed_past_the_allowance_counts_from_its_last_host_frame() {
  Rig rig;
  const uint64_t t = rig.now;
  uint64_t last = t;
  for (uint64_t at = 0; at <= 2 * kAllowance; at += kStep) {
    rig.now = t + at;
    rig.publish(rig.now, 5);
    CHECK(rig.tick().delivered == Delivered::HostFrame);
    last = rig.now;
  }
  rig.walk_to(last + kLimit);
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.walk_to(last + kAllowance - 1);
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.now += 1;
  CHECK(rig.tick().delivered == Delivered::NotRunning);
}

void a_host_never_seen_starting_gives_not_running() {
  Rig rig;
  CHECK(rig.tick().delivered == Delivered::NotRunning);
  CHECK(rig.absent() == Delivered::NotRunning);
}

void an_unknown_host_state_is_read_as_running() {
  Rig rig(7);
  rig.publish(rig.now, 5);
  CHECK(rig.tick().delivered == Delivered::HostFrame);
}

// The first try fails (the writer moved on during the copy); the second
// takes the newly published frame, not the old value again.
void the_second_try_uses_a_freshly_loaded_published_value() {
  Rig rig;
  rig.publish(rig.now, 5);
  static bool acted;
  acted = false;
  const TickResult r = rig.tick([](void *self) {
    auto *rig = static_cast<Rig *>(self);
    if (!acted) {
      acted = true;
      rig->break_sequence();
      rig->publish(rig->now, 6);
    }
  });
  CHECK(r.delivered == Delivered::HostFrame);
  CHECK(rig.dst == rig.expected());
}

// The first try finds a consistent but stale slot while the host has
// published a newer frame since: the second try takes the newer one.
void a_stale_slot_with_a_newer_published_frame_delivers_the_newer_one() {
  Rig rig;
  rig.publish(rig.now - kLimit, 5);
  static bool acted;
  acted = false;
  const TickResult r = rig.tick([](void *self) {
    auto *rig = static_cast<Rig *>(self);
    if (!acted) {
      acted = true;
      rig->publish(rig->now, 6);
    }
  });
  CHECK(r.delivered == Delivered::HostFrame);
  CHECK(rig.dst == rig.expected());
}

// The first try is torn (the writer laps it and publishes a frame already
// stale); the second finds that stale frame: the neutral frame, exactly.
void a_torn_first_try_then_a_stale_second_gives_the_neutral_frame() {
  Rig rig;
  rig.publish(rig.now, 5);
  static bool acted;
  acted = false;
  const TickResult r = rig.tick([](void *self) {
    auto *rig = static_cast<Rig *>(self);
    if (!acted) {
      acted = true;
      rig->break_sequence();
      rig->publish(rig->now - kLimit, 6);
    }
  });
  CHECK(r.delivered != Delivered::HostFrame &&
        r.delivered != Delivered::Nothing);
  CHECK(rig.dst_is_neutral());
}

void a_published_value_that_wrapped_through_zero_is_read() {
  Rig rig;
  rig.published = 0xFFFFFFFC;
  rig.publish(rig.now, 5); // 0xFFFFFFFE
  rig.publish(rig.now, 6); // wraps to 0, slot 0
  CHECK(rig.published == 0);
  const TickResult r = rig.tick();
  CHECK(r.delivered == Delivered::HostFrame);
  CHECK(rig.dst == rig.expected());
}

// Lapped twice with no frame delivered before: the sample holds the neutral
// frame exactly, never what the failed copies left.
void nothing_is_delivered_from_a_torn_conversion() {
  Rig rig;
  rig.publish(rig.now, 5);
  const TickResult r = rig.tick(Rig::lap);
  CHECK(r.delivered == Delivered::Neutral);
  CHECK(rig.dst_is_neutral());
}

void a_section_whose_sequence_never_matches_and_published_never_moves_gives_the_placeholder() {
  Rig rig;
  rig.publish(rig.now, 5);
  rig.break_sequence();
  for (int i = 0; i < 3; ++i) {
    rig.now += 33000;
    const TickResult r = rig.tick();
    CHECK(r.delivered == Delivered::NotRunning && !r.keep_open);
    CHECK(rig.dst_is_neutral());
  }
}

void two_failed_tries_with_a_stable_published_value_on_a_first_tick_give_the_placeholder_kind() {
  Rig rig(GARIM_HOST_STARTING);
  rig.publish(rig.now, 5);
  rig.break_sequence();
  const TickResult r = rig.tick();
  CHECK(r.delivered == Delivered::Neutral &&
        !r.keep_open); // inside the allowance
}

void two_failed_tries_with_a_moving_published_value_give_neutral() {
  Rig rig;
  rig.publish(rig.now, 5);
  const TickResult r = rig.tick(Rig::lap);
  CHECK(r.delivered == Delivered::Neutral && r.keep_open);
}

// --- Which placeholder: the latest sign (ADR-0021, "Freshness") -----------
//
// A run is a fresh WaitState; the process's word is Rig::word. A tick with
// no trusted view is Rig::absent; a header that says "starting" is a section
// tick of a Rig made with GARIM_HOST_STARTING. Rig::walk_to moves the clock
// with the streaming thread stepping on the way, so a test that is not about
// gaps never makes one.

void a_decided_start_shows_neutral_until_the_allowance_ends() {
  Rig rig;
  const uint64_t t = rig.now;
  rig.start_own(t);
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now = t + kAllowance - 1;
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now = t + kAllowance;
  CHECK(rig.absent() == Delivered::NotRunning);
  CHECK(!rig.wait.has_sign);
}

void a_start_that_fails_says_not_running() {
  Rig rig;
  rig.start_own(rig.now);
  CHECK(rig.absent() == Delivered::Neutral);
  rig.word = 0; // the work item cleared its stamp
  rig.now += 1000;
  CHECK(rig.absent() == Delivered::NotRunning);
  CHECK(rig.wait.remembered == 0);
}

void a_runs_own_start_after_an_expired_inherited_stamp_shows_neutral() {
  Rig rig;
  const uint64_t inherited = rig.now;
  rig.word = inherited; // another instance's start
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now = inherited + kAllowance;
  CHECK(rig.absent() == Delivered::NotRunning);
  rig.start_own(rig.now);
  CHECK(rig.absent() == Delivered::Neutral);
}

// A section is held but has no fresh frame (nothing published): the word
// decides there as it does with no section.
void a_held_view_with_no_fresh_frame_reads_the_word_too() {
  Rig rig;
  CHECK(rig.tick().delivered == Delivered::NotRunning);
  rig.word = rig.now;
  CHECK(rig.tick().delivered == Delivered::Neutral);
}

// The word and the header each count, from their own times: the later one
// ends last.
void a_stamp_and_a_starting_header_on_one_tick_count_from_the_later() {
  Rig rig(GARIM_HOST_STARTING);
  const uint64_t t = rig.now;
  const uint64_t stamp = t - 2000000;
  rig.word = stamp;
  CHECK(rig.tick().delivered == Delivered::Neutral);
  CHECK(rig.wait.remembered == stamp && rig.wait.sign == t);
  rig.walk_to(stamp + kAllowance);
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.walk_to(t + kAllowance - 1);
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.now += 1;
  CHECK(rig.tick().delivered == Delivered::NotRunning);
}

void a_runs_own_start_that_fails_after_an_inherited_stamp_says_not_running() {
  Rig rig;
  rig.word = rig.now; // another instance's start
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now += 1000000;
  rig.start_own(rig.now);
  CHECK(rig.absent() == Delivered::Neutral);
  rig.word = 0;
  rig.now += 1000;
  CHECK(rig.absent() == Delivered::NotRunning);
}

void a_failed_start_after_the_header_said_starting_stays_neutral_until_the_allowance_ends() {
  Rig rig(GARIM_HOST_STARTING);
  const uint64_t t = rig.now;
  rig.start_own(t);
  CHECK(rig.tick().delivered == Delivered::Neutral); // the header said so
  rig.word = 0;
  rig.walk_to(t + kAllowance - 1);
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now = t + kAllowance;
  CHECK(rig.absent() == Delivered::NotRunning);
}

// A later stamp that counts is taken: the word's count runs from it.
void another_stamp_in_the_word_is_not_a_clear() {
  Rig rig;
  const uint64_t t = rig.now;
  rig.start_own(t);
  rig.word = t + 1000; // a later stamp, not "none"
  rig.now = t + kAllowance - 1;
  CHECK(rig.absent() == Delivered::Neutral);
  CHECK(rig.wait.remembered == t + 1000);
  rig.now = t + kAllowance;
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now = t + 1000 + kAllowance;
  CHECK(rig.absent() == Delivered::NotRunning);
}

// The run's own start ran out; that start fails and is cleared; a start by
// another instance after that counts.
void after_the_runs_own_start_ran_out_and_is_cleared_another_instances_start_shows_neutral() {
  Rig rig;
  rig.word = rig.now; // another instance's start
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now += kAllowance;
  CHECK(rig.absent() == Delivered::NotRunning);
  rig.start_own(rig.now);
  CHECK(rig.absent() == Delivered::Neutral);
  rig.word = 0;
  CHECK(rig.absent() == Delivered::NotRunning);
  CHECK(rig.wait.remembered == 0);
  const uint64_t other = rig.now + 500000;
  rig.now = other;
  rig.word = other;
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now = other + kAllowance;
  CHECK(rig.absent() == Delivered::NotRunning);
}

void a_stamp_and_a_starting_header_on_one_tick_then_a_clear_stays_neutral() {
  Rig rig(GARIM_HOST_STARTING);
  const uint64_t t = rig.now;
  rig.word = t;
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.word = 0;
  rig.walk_to(t + kAllowance - 1);
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now = t + kAllowance;
  CHECK(rig.absent() == Delivered::NotRunning);
}

void after_a_cleared_start_a_hand_started_host_shows_neutral() {
  Rig rig;
  rig.start_own(rig.now);
  rig.word = 0;
  CHECK(rig.absent() == Delivered::NotRunning);
  Rig host(GARIM_HOST_STARTING); // started by hand
  host.now = rig.now + 1000;
  host.wait = rig.wait;
  CHECK(host.tick().delivered == Delivered::Neutral);
}

void a_refusal_says_not_running() {
  Rig rig; // nothing begun, the word empty
  CHECK(rig.absent() == Delivered::NotRunning);
  CHECK(!rig.wait.has_sign && rig.wait.remembered == 0);
}

void the_other_instance_in_the_process_sees_the_start() {
  Rig first;
  first.start_own(first.now);
  Rig second;
  second.now = first.now + 1000;
  second.word = first.word;
  CHECK(second.absent() == Delivered::Neutral);
}

// Each new "starting" is a new start of the host's loop and gives one more
// allowance: late inside a count, after a count from the run's own start
// ran out, and after a count from a proof ran out.
void a_starting_header_after_the_allowance_counts_anew() {
  Rig late(GARIM_HOST_STARTING);
  const uint64_t t = late.now;
  late.start_own(t);
  CHECK(late.absent() == Delivered::Neutral);
  late.walk_to(t + kAllowance - 1);
  CHECK(late.tick().delivered == Delivered::Neutral); // "starting", late
  late.walk_to(t + 2 * kAllowance - 2);
  CHECK(late.tick().delivered == Delivered::Neutral);
  late.now += 1;
  CHECK(late.tick().delivered == Delivered::NotRunning);

  Rig over(GARIM_HOST_STARTING);
  over.start_own(over.now);
  over.walk_to(over.now + kAllowance);
  CHECK(over.absent() == Delivered::NotRunning);
  CHECK(over.tick().delivered == Delivered::Neutral);

  Rig proved;
  const uint64_t looked = proved.now;
  note_first_look(proved.wait, looked);
  note_proof(proved.wait, false);
  CHECK(proved.absent() == Delivered::Neutral);
  proved.walk_to(looked + kAllowance);
  CHECK(proved.absent() == Delivered::NotRunning);
  test::set_state(proved.view, GARIM_HOST_STARTING);
  CHECK(proved.tick().delivered == Delivered::Neutral);
  CHECK(proved.wait.sign == proved.now);
}

void a_start_after_a_long_pause_shows_neutral() {
  Rig rig;
  rig.start_own(rig.now);
  rig.now += kAllowance;
  CHECK(rig.absent() == Delivered::NotRunning);
  rig.now += 3600 * kFrequency; // paused for an hour
  rig.wait = WaitState{};       // the next run
  rig.start_own(rig.now);
  CHECK(rig.absent() == Delivered::Neutral);
}

void an_instance_that_runs_after_the_others_start_shows_neutral() {
  Rig rig;
  const uint64_t first = rig.now;
  rig.word = first; // the other instance's start
  rig.now = first + 1000000;
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now = first + kAllowance;
  CHECK(rig.absent() == Delivered::NotRunning);
}

void a_stop_and_run_inside_a_start_shows_neutral() {
  Rig rig;
  const uint64_t first = rig.now;
  rig.start_own(first);
  rig.now = first + 1000000;
  rig.wait = WaitState{}; // Stop, then Run
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now = first + kAllowance;
  CHECK(rig.absent() == Delivered::NotRunning);
}

void a_later_start_elsewhere_counts_anew() {
  Rig rig;
  rig.start_own(rig.now);
  rig.now += kAllowance;
  CHECK(rig.absent() == Delivered::NotRunning);
  const uint64_t later = rig.now;
  rig.word = later; // another instance starts later
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now = later + kAllowance - 1;
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now += 1;
  CHECK(rig.absent() == Delivered::NotRunning);
}

void a_pause_and_run_forgets_the_old_runs_header_time() {
  Rig rig(GARIM_HOST_STARTING);
  const uint64_t t = rig.now;
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.wait = WaitState{}; // Pause, then Run
  rig.now = t + 3000000;
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.walk_to(t + kAllowance);
  CHECK(rig.tick().delivered == Delivered::Neutral); // the old count is gone
  rig.walk_to(t + 3000000 + kAllowance);
  CHECK(rig.tick().delivered == Delivered::NotRunning);
}

// The old stamp expired before this run began.
void a_hand_started_host_after_an_old_start_shows_neutral() {
  Rig rig(GARIM_HOST_STARTING);
  rig.word = rig.now - 2 * kAllowance;
  CHECK(rig.tick().delivered == Delivered::Neutral);
  CHECK(rig.wait.remembered == 0);
}

// An hour of frames after the header, then the host dies: its old signs do
// not hold the neutral frame.
void a_starting_header_seen_with_a_fresh_frame_then_a_host_death_long_after_says_not_running() {
  Rig rig(GARIM_HOST_STARTING);
  rig.publish(rig.now, 5);
  CHECK(rig.tick().delivered == Delivered::HostFrame);
  CHECK(rig.wait.has_sign);
  rig.walk_to(rig.now + 3600 * kFrequency);
  CHECK(rig.absent() == Delivered::NotRunning);
}

// A submit that failed starts nothing, so it is no start of the run's own
// to count from.
void a_failed_submit_after_the_allowance_stays_not_running() {
  Rig rig;
  rig.start_own(rig.now);
  rig.now += kAllowance;
  CHECK(rig.absent() == Delivered::NotRunning);
  rig.word = 0; // the failed submit cleared its stamp; no own start begun
  CHECK(rig.absent() == Delivered::NotRunning);
  CHECK(rig.wait.remembered == 0);
}

// A lap proves a running host: a sign, as a delivered host frame is.
void a_lapped_readers_tick_is_a_sign_for_one_allowance() {
  Rig rig;
  rig.publish(rig.now, 5);
  const uint64_t t = rig.now;
  const TickResult r = rig.tick(Rig::lap);
  CHECK(r.delivered == Delivered::Neutral && r.served);
  CHECK(rig.wait.has_sign && rig.wait.sign == t);
  rig.walk_to(t + kAllowance - 1);
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now += 1;
  CHECK(rig.absent() == Delivered::NotRunning);
}

void a_stamp_in_the_future_counts_as_inside() {
  Rig rig;
  rig.word = rig.now + 1000; // stamped by another thread after our clock
  CHECK(rig.absent() == Delivered::Neutral);
  CHECK(rig.wait.remembered == rig.word);
}

// A later stamp in the word is taken beside a count from a header; the
// later of the two ends last.
void a_later_stamp_counts_beside_a_header_count() {
  Rig rig(GARIM_HOST_STARTING);
  const uint64_t t = rig.now;
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.word = t + 2000000; // another instance starts later
  rig.walk_to(t + kAllowance);
  CHECK(rig.absent() == Delivered::Neutral);
  rig.walk_to(t + 2000000 + kAllowance);
  CHECK(rig.absent() == Delivered::NotRunning);
}

void a_starting_header_frozen_past_the_allowance_says_not_running() {
  Rig rig(GARIM_HOST_STARTING);
  const uint64_t t = rig.now;
  CHECK(rig.tick().delivered == Delivered::Neutral);
  for (uint64_t at = kStep; at < kAllowance; at += kStep) {
    rig.now = t + at;
    CHECK(rig.tick().delivered == Delivered::Neutral);
  }
  rig.now = t + kAllowance;
  CHECK(rig.tick().delivered == Delivered::NotRunning);
  rig.now += 1000;
  CHECK(rig.tick().delivered == Delivered::NotRunning);
}

void a_clear_first_seen_after_the_allowance_says_not_running() {
  Rig rig;
  const uint64_t t = rig.now;
  rig.start_own(t);
  rig.word = 0;
  rig.now = t + kAllowance; // no tick saw the clear inside the allowance
  CHECK(rig.absent() == Delivered::NotRunning);
  CHECK(rig.wait.remembered == 0);
}

void served_is_said_for_a_starting_header_and_a_host_frame_only() {
  Rig starting(GARIM_HOST_STARTING);
  CHECK(starting.tick().served);
  Rig framed;
  framed.publish(framed.now, 5);
  CHECK(framed.tick().served);
  Rig stale;
  CHECK(!stale.tick().served);
}

// --- The process's word: a second time beside the sign --------------------

// A cleared word ends the word's own count and never shortens a sign's.
void a_cleared_word_ends_its_own_count_and_an_older_valid_sign_still_holds() {
  Rig rig;
  const uint64_t t = rig.now;
  rig.publish(t, 5);
  CHECK(rig.tick().delivered == Delivered::HostFrame);
  rig.walk_to(t + kGap);
  rig.word = rig.now; // another instance's start, later than the sign
  CHECK(rig.absent() == Delivered::Neutral);
  rig.walk_to(t + 2 * kGap);
  rig.word = 0;
  CHECK(rig.absent() == Delivered::Neutral); // the host frame's sign holds
  rig.walk_to(t + kAllowance);
  CHECK(rig.absent() == Delivered::NotRunning);
  // Its own count: the only thing that held the neutral frame.
  rig.walk_to(t + kAllowance + kGap);
  rig.word = rig.now;
  CHECK(rig.absent() == Delivered::Neutral);
  rig.walk_to(rig.now + kGap);
  rig.word = 0;
  CHECK(rig.absent() == Delivered::NotRunning);
}

void a_word_cleared_after_a_later_host_frame_does_not_end_the_count() {
  Rig rig;
  const uint64_t t = rig.now;
  rig.word = t;
  CHECK(rig.absent() == Delivered::Neutral);
  rig.walk_to(t + kGap);
  rig.publish(rig.now, 5);
  const uint64_t fed = rig.now;
  CHECK(rig.tick().delivered == Delivered::HostFrame);
  rig.walk_to(t + 2 * kGap);
  rig.word = 0;
  CHECK(rig.absent() == Delivered::Neutral);
  rig.walk_to(fed + kAllowance - 1);
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now += 1;
  CHECK(rig.absent() == Delivered::NotRunning);
}

// --- Gaps: a step more than the beat timeout after the run's last one ------
//
// A gap is a sleep, a suspended process or a stalled machine; it gives a
// sign only when armed (a host frame, a new "starting", a changed beat or
// the run's first look since the last gap sign).

void a_gap_gives_a_sign_only_when_armed() {
  Rig rig;
  const uint64_t t0 = rig.now;
  CHECK(rig.absent() == Delivered::NotRunning); // the run's first step
  rig.now = t0 + 2 * kGap;
  CHECK(rig.absent() == Delivered::NotRunning); // nothing armed it
  CHECK(!rig.wait.has_sign);
  note_beat_changed(rig.wait);
  rig.now = t0 + 4 * kGap;
  CHECK(rig.absent() == Delivered::Neutral);
  CHECK(rig.wait.has_sign && rig.wait.sign == rig.now && !rig.wait.armed);
}

void a_gap_sign_disarms() {
  Rig rig;
  CHECK(rig.absent() == Delivered::NotRunning);
  note_beat_changed(rig.wait);
  rig.now += 2 * kGap;
  CHECK(rig.absent() == Delivered::Neutral);
  const uint64_t sign = rig.now;
  rig.now = sign + 2 * kGap;
  CHECK(rig.absent() == Delivered::Neutral);
  CHECK(rig.wait.sign == sign); // the second gap gave nothing
  rig.now = sign + kAllowance;
  CHECK(rig.absent() == Delivered::NotRunning);
}

void a_step_no_later_than_the_threshold_is_no_gap() {
  Rig rig;
  const uint64_t t0 = rig.now;
  CHECK(rig.absent() == Delivered::NotRunning);
  note_beat_changed(rig.wait);
  rig.now = t0 + kGap;
  CHECK(rig.absent() == Delivered::NotRunning);
  CHECK(rig.wait.armed);
  rig.now += kGap + 1;
  CHECK(rig.absent() == Delivered::Neutral);
}

void a_clock_that_steps_back_is_no_gap() {
  Rig rig;
  const uint64_t t0 = rig.now;
  CHECK(rig.absent() == Delivered::NotRunning);
  note_beat_changed(rig.wait);
  rig.now = t0 - 2 * kGap;
  CHECK(rig.absent() == Delivered::NotRunning);
  CHECK(!rig.wait.has_sign && rig.wait.armed);
}

void only_the_first_look_arms_a_gap() {
  Rig rig;
  const uint64_t t0 = rig.now;
  note_first_look(rig.wait, t0);
  CHECK(rig.absent() == Delivered::NotRunning);
  rig.now = t0 + 2 * kGap;
  CHECK(rig.absent() == Delivered::Neutral);
  const uint64_t sign = rig.now;
  note_first_look(rig.wait, rig.now); // a later look of the run
  CHECK(!rig.wait.armed);
  rig.now = sign + 2 * kGap;
  CHECK(rig.absent() == Delivered::Neutral);
  CHECK(rig.wait.sign == sign);
}

void a_host_frame_on_the_step_after_a_gap_arms_the_next_gap() {
  Rig rig;
  rig.publish(rig.now, 5);
  CHECK(rig.tick().delivered == Delivered::HostFrame);
  rig.now += 30 * kFrequency;
  rig.publish(rig.now, 6);
  CHECK(rig.tick().delivered == Delivered::HostFrame);
  rig.now += 30 * kFrequency;
  CHECK(rig.tick().delivered == Delivered::Neutral); // stale, after a gap
  CHECK(rig.wait.sign == rig.now);
}

// The seam between the two checks moves the clock by more than the
// threshold: the gap is judged at the tick's last clock read and takes one
// sign for the one arm. When the tick's header newly says "starting", that
// sign comes first, at the tick's first clock read, and the gap's after it.
void a_gap_inside_a_tick_takes_one_sign_for_one_arm() {
  static uint64_t seen;
  const auto stall = [](void *self) {
    auto *rig = static_cast<Rig *>(self);
    seen = rig->wait.has_sign ? rig->wait.sign : 0;
    rig->now += 2 * kGap;
  };
  {
    Rig rig;
    rig.publish(rig.now, 5);
    const uint64_t fed = rig.now;
    CHECK(rig.tick().delivered == Delivered::HostFrame);
    rig.now += 33333;
    rig.publish(rig.now, 6);
    CHECK(rig.tick(stall).delivered == Delivered::Neutral);
    CHECK(seen == fed);
    CHECK(rig.wait.sign == fed + 33333 + 2 * kGap && !rig.wait.armed);
  }
  {
    Rig rig;
    rig.publish(rig.now, 5);
    CHECK(rig.tick().delivered == Delivered::HostFrame);
    test::set_state(rig.view, GARIM_HOST_STARTING);
    rig.now += 33333;
    const uint64_t header = rig.now;
    rig.publish(rig.now, 6);
    CHECK(rig.tick(stall).delivered == Delivered::Neutral);
    CHECK(seen == header);
    CHECK(rig.wait.sign == header + 2 * kGap && !rig.wait.armed);
  }
}

// The gap is judged at the tick's first clock read, before the header's
// sign arms: a first "starting" after a long silence keeps its own arm for
// the next gap.
void a_gap_before_a_first_starting_header_leaves_the_headers_arm() {
  Rig rig;
  CHECK(rig.tick().delivered == Delivered::NotRunning); // an unarmed step
  test::set_state(rig.view, GARIM_HOST_STARTING);
  rig.now += 30 * kFrequency;
  CHECK(rig.tick().delivered == Delivered::Neutral);
  CHECK(rig.wait.armed);
  test::set_state(rig.view, GARIM_HOST_RUNNING);
  rig.now += 30 * kFrequency;
  CHECK(rig.tick().delivered == Delivered::Neutral);
  CHECK(rig.wait.sign == rig.now);
}

// The lapped path notes its step before the lap's sign: a lap after a long
// silence spends the old arm on that step and keeps its own. A tick inside
// the beat timeout after it is no gap, so the lap's arm waits for the next.
void a_gap_before_a_lap_leaves_the_laps_arm() {
  Rig rig;
  CHECK(rig.tick().delivered == Delivered::NotRunning); // an unarmed step
  rig.now += 33333;
  rig.publish(rig.now, 5);
  CHECK(rig.tick(Rig::lap).delivered == Delivered::Neutral); // arms
  rig.now += 30 * kFrequency;
  const uint64_t lapped = rig.now;
  CHECK(rig.tick(Rig::lap).delivered == Delivered::Neutral);
  CHECK(rig.wait.armed && rig.wait.sign == lapped);
  rig.now = lapped + kLimit; // the lap's frames are stale: no frame
  CHECK(rig.tick().delivered == Delivered::Neutral);
  CHECK(rig.wait.armed && rig.wait.sign == lapped);
  rig.now += 30 * kFrequency;
  CHECK(rig.tick().delivered == Delivered::Neutral);
  CHECK(rig.wait.sign == rig.now);
}

// --- A resting host's beat (ADR-0021, "Freshness": a resting host's beat
// is proof of a start) --------------------------------------------------------
//
// The run's first look at a held table is Rig::look; a change of the host's
// beat seen while the run is not served is Rig::prove, which also arms a
// gap, as FrameSource hands it on.

struct Waking : Rig {
  using Rig::Rig;
  uint64_t looked_at = 0;
  void look() {
    looked_at = now;
    note_first_look(wait, now);
  }
  void prove() {
    note_beat_changed(wait);
    note_proof(wait, false);
  }
};

void a_proof_inside_the_allowance_counts_from_the_first_look() {
  Waking rig;
  rig.look();
  rig.now += 100000;
  rig.prove();
  CHECK(rig.absent() == Delivered::Neutral);
  CHECK(rig.wait.has_sign && rig.wait.sign == rig.looked_at);
  rig.walk_to(rig.looked_at + kAllowance - 1);
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now = rig.looked_at + kAllowance;
  CHECK(rig.absent() == Delivered::NotRunning);
}

void a_proof_after_the_allowance_takes_no_sign() {
  Waking rig;
  rig.look();
  rig.now += kAllowance;
  rig.prove();
  CHECK(rig.absent() == Delivered::NotRunning);
  CHECK(!rig.wait.has_sign && !rig.wait.proof);
  // A later "starting" header still counts, as for a run with no proof.
  rig.now += 1000;
  test::set_state(rig.view, GARIM_HOST_STARTING);
  CHECK(rig.tick().delivered == Delivered::Neutral);
}

void the_allowance_counts_from_the_first_look_not_from_the_proof() {
  Waking rig;
  rig.look();
  rig.now += 2000000;
  rig.prove();
  CHECK(rig.absent() == Delivered::Neutral);
  rig.walk_to(rig.looked_at + kAllowance);
  CHECK(rig.absent() == Delivered::NotRunning);
}

void a_word_and_a_proof_on_one_tick_both_count() {
  Waking rig;
  rig.look();
  rig.now += 1000;
  rig.word = rig.now - 500;
  rig.prove();
  CHECK(rig.absent() == Delivered::Neutral);
  CHECK(rig.wait.remembered == rig.word);
  CHECK(rig.wait.sign == rig.looked_at && rig.wait.proof_spent);
}

void a_starting_header_and_a_proof_on_one_tick_count_from_the_later() {
  Waking rig(GARIM_HOST_STARTING);
  rig.look();
  rig.now += 1000;
  rig.prove();
  CHECK(rig.tick().delivered == Delivered::Neutral);
  CHECK(rig.wait.sign == rig.now && rig.wait.starting);
  CHECK(!rig.wait.proof && rig.wait.proof_spent);
}

void a_proof_beside_the_runs_own_start_counts_from_the_first_look() {
  Waking rig;
  const uint64_t t = rig.now;
  rig.start_own(t);
  rig.now += 1000;
  rig.look();
  rig.prove();
  CHECK(rig.absent() == Delivered::Neutral);
  CHECK(rig.wait.remembered == t && rig.wait.sign == rig.looked_at);
}

void a_proof_under_a_stopping_header_is_not_kept_after_the_header_goes() {
  Waking rig(GARIM_HOST_STOPPING);
  rig.look();
  rig.prove();
  const TickResult r = rig.tick();
  CHECK(r.delivered == Delivered::NotRunning && r.stopping);
  CHECK(!rig.wait.has_sign && !rig.wait.proof);
  test::set_state(rig.view, GARIM_HOST_RUNNING);
  rig.now += 1000;
  const TickResult after = rig.tick();
  CHECK(after.delivered == Delivered::NotRunning && !after.stopping);
  CHECK(!rig.wait.has_sign);
}

// No let-go ends a count: a beat that stood still past its timeout (the
// moment a filter lets go of the table) changes nothing here.
void a_proof_counts_from_the_first_look_and_nothing_ends_it_early() {
  Waking rig;
  rig.look();
  rig.prove();
  CHECK(rig.absent() == Delivered::Neutral);
  rig.walk_to(rig.looked_at + kGap + kGap / 2);
  CHECK(rig.absent() == Delivered::Neutral);
  rig.walk_to(rig.looked_at + kAllowance - 1);
  CHECK(rig.absent() == Delivered::Neutral);
  rig.now += 1;
  CHECK(rig.absent() == Delivered::NotRunning);
}

void a_flapping_beat_gets_one_allowance_and_no_more() {
  Waking rig;
  rig.look();
  rig.prove();
  CHECK(rig.absent() == Delivered::Neutral);
  rig.walk_to(rig.looked_at + kGap + kGap / 2);
  CHECK(rig.absent() == Delivered::Neutral);
  rig.walk_to(rig.now + kStep);
  rig.prove(); // the beat moves again, well inside the allowance
  CHECK(rig.absent() == Delivered::Neutral);
  CHECK(rig.wait.sign == rig.looked_at);
  rig.walk_to(rig.looked_at + kAllowance);
  CHECK(rig.absent() == Delivered::NotRunning);
  rig.walk_to(rig.now + kStep);
  rig.prove();
  CHECK(rig.absent() == Delivered::NotRunning);
}

// A proof dropped under "stopping" is not the run's one count: a later
// proof inside the allowance still counts.
void a_dropped_proof_does_not_spend_the_count() {
  Waking stopping(GARIM_HOST_STOPPING);
  stopping.look();
  stopping.prove();
  CHECK(stopping.tick().delivered == Delivered::NotRunning);
  test::set_state(stopping.view, GARIM_HOST_RUNNING);
  stopping.now += 1000;
  stopping.prove();
  CHECK(stopping.tick().delivered == Delivered::Neutral);
  CHECK(stopping.wait.sign == stopping.looked_at);
}

// Each condition of withholding, alone, turned off; the bound's edge.
void withheld_is_true_only_inside_the_bound_holding_and_not_stopping() {
  const uint64_t t = 1000000000;
  WaitState looked;
  note_first_look(looked, t);
  CHECK(withheld(looked, Delivered::NotRunning, true, false, t, kLimit));
  CHECK(withheld(looked, Delivered::NotRunning, true, false, t + kLimit - 1,
                 kLimit));
  CHECK(!withheld(looked, Delivered::NotRunning, true, false, t + kLimit,
                  kLimit));
  for (const Delivered kind :
       {Delivered::HostFrame, Delivered::Neutral, Delivered::Nothing}) {
    CHECK(!withheld(looked, kind, true, false, t, kLimit));
  }
  CHECK(!withheld(looked, Delivered::NotRunning, false, false, t, kLimit));
  CHECK(!withheld(looked, Delivered::NotRunning, true, true, t, kLimit));
  CHECK(!withheld(WaitState{}, Delivered::NotRunning, true, false, t, kLimit));
  WaitState proved = looked;
  proved.proved = true;
  CHECK(!withheld(proved, Delivered::NotRunning, true, false, t, kLimit));
}

// A run that has taken any sign, even one long expired, or holds a word's
// stamp, is not withheld.
void withheld_needs_a_run_with_no_sign() {
  const uint64_t t = 1000000000;
  WaitState looked;
  note_first_look(looked, t);
  CHECK(withheld(looked, Delivered::NotRunning, true, false, t, kLimit));
  WaitState signed_long_ago = looked;
  signed_long_ago.has_sign = true;
  signed_long_ago.sign = t - 100 * kAllowance;
  CHECK(!withheld(signed_long_ago, Delivered::NotRunning, true, false, t,
                  kLimit));
  WaitState word = looked;
  word.remembered = t;
  CHECK(!withheld(word, Delivered::NotRunning, true, false, t, kLimit));
}

void a_cleared_word_alone_is_not_running_and_withheld_by_the_rule() {
  Waking rig;
  rig.start_own(rig.now);
  rig.look();
  CHECK(rig.absent() == Delivered::Neutral);
  rig.word = 0;
  rig.now += 1000;
  CHECK(rig.absent() == Delivered::NotRunning);
  CHECK(rig.wait.remembered == 0 && !rig.wait.has_sign);
  CHECK(
      withheld(rig.wait, Delivered::NotRunning, true, false, rig.now, kLimit));
}

void a_clock_that_steps_back_withholds_nothing() {
  WaitState w;
  note_first_look(w, 1000000000);
  CHECK(
      !withheld(w, Delivered::NotRunning, true, false, 1000000000 - 1, kLimit));
  Waking rig;
  rig.look();
  rig.now -= 1;
  rig.prove();
  CHECK(rig.absent() == Delivered::NotRunning);
}

} // namespace

int main() {
  RUN(a_published_fresh_frame_is_delivered_converted);
  RUN(a_slot_being_written_when_the_copy_starts_is_not_delivered);
  RUN(a_frame_changed_during_the_copy_is_not_delivered);
  RUN(a_tick_whose_two_tries_fail_delivers_nothing);
  RUN(ticks_that_keep_failing_give_the_placeholder_within_the_limit);
  RUN(a_reader_always_lapped_gets_neutral_not_not_running);
  RUN(a_frame_older_than_the_limit_gives_the_placeholder);
  RUN(a_frame_that_goes_stale_during_the_copy_is_not_delivered);
  RUN(an_unpublished_section_reads_as_stale);
  RUN(a_stopping_host_gives_the_placeholder_at_once);
  RUN(neutral_while_starting_then_not_running_after_the_allowance);
  RUN(starting_held_for_ever_gives_not_running_after_the_allowance_across_reopens);
  RUN(a_starting_header_after_the_section_was_gone_counts_anew);
  RUN(a_starting_header_that_went_and_came_back_counts_anew);
  RUN(a_stopping_header_inside_the_allowance_of_a_host_frame_is_neutral);
  RUN(a_run_fed_past_the_allowance_counts_from_its_last_host_frame);
  RUN(a_host_never_seen_starting_gives_not_running);
  RUN(an_unknown_host_state_is_read_as_running);
  RUN(the_second_try_uses_a_freshly_loaded_published_value);
  RUN(a_stale_slot_with_a_newer_published_frame_delivers_the_newer_one);
  RUN(a_torn_first_try_then_a_stale_second_gives_the_neutral_frame);
  RUN(a_published_value_that_wrapped_through_zero_is_read);
  RUN(nothing_is_delivered_from_a_torn_conversion);
  RUN(a_section_whose_sequence_never_matches_and_published_never_moves_gives_the_placeholder);
  RUN(two_failed_tries_with_a_stable_published_value_on_a_first_tick_give_the_placeholder_kind);
  RUN(two_failed_tries_with_a_moving_published_value_give_neutral);
  RUN(a_decided_start_shows_neutral_until_the_allowance_ends);
  RUN(a_start_that_fails_says_not_running);
  RUN(a_runs_own_start_after_an_expired_inherited_stamp_shows_neutral);
  RUN(a_held_view_with_no_fresh_frame_reads_the_word_too);
  RUN(a_stamp_and_a_starting_header_on_one_tick_count_from_the_later);
  RUN(a_runs_own_start_that_fails_after_an_inherited_stamp_says_not_running);
  RUN(a_failed_start_after_the_header_said_starting_stays_neutral_until_the_allowance_ends);
  RUN(another_stamp_in_the_word_is_not_a_clear);
  RUN(after_the_runs_own_start_ran_out_and_is_cleared_another_instances_start_shows_neutral);
  RUN(a_stamp_and_a_starting_header_on_one_tick_then_a_clear_stays_neutral);
  RUN(after_a_cleared_start_a_hand_started_host_shows_neutral);
  RUN(a_refusal_says_not_running);
  RUN(the_other_instance_in_the_process_sees_the_start);
  RUN(a_starting_header_after_the_allowance_counts_anew);
  RUN(a_start_after_a_long_pause_shows_neutral);
  RUN(an_instance_that_runs_after_the_others_start_shows_neutral);
  RUN(a_stop_and_run_inside_a_start_shows_neutral);
  RUN(a_later_start_elsewhere_counts_anew);
  RUN(a_pause_and_run_forgets_the_old_runs_header_time);
  RUN(a_hand_started_host_after_an_old_start_shows_neutral);
  RUN(a_starting_header_seen_with_a_fresh_frame_then_a_host_death_long_after_says_not_running);
  RUN(a_failed_submit_after_the_allowance_stays_not_running);
  RUN(a_lapped_readers_tick_is_a_sign_for_one_allowance);
  RUN(a_stamp_in_the_future_counts_as_inside);
  RUN(a_later_stamp_counts_beside_a_header_count);
  RUN(a_starting_header_frozen_past_the_allowance_says_not_running);
  RUN(a_clear_first_seen_after_the_allowance_says_not_running);
  RUN(served_is_said_for_a_starting_header_and_a_host_frame_only);
  RUN(a_cleared_word_ends_its_own_count_and_an_older_valid_sign_still_holds);
  RUN(a_word_cleared_after_a_later_host_frame_does_not_end_the_count);
  RUN(a_gap_gives_a_sign_only_when_armed);
  RUN(a_gap_sign_disarms);
  RUN(a_step_no_later_than_the_threshold_is_no_gap);
  RUN(a_clock_that_steps_back_is_no_gap);
  RUN(only_the_first_look_arms_a_gap);
  RUN(a_host_frame_on_the_step_after_a_gap_arms_the_next_gap);
  RUN(a_gap_inside_a_tick_takes_one_sign_for_one_arm);
  RUN(a_gap_before_a_first_starting_header_leaves_the_headers_arm);
  RUN(a_gap_before_a_lap_leaves_the_laps_arm);
  RUN(a_proof_inside_the_allowance_counts_from_the_first_look);
  RUN(a_proof_after_the_allowance_takes_no_sign);
  RUN(the_allowance_counts_from_the_first_look_not_from_the_proof);
  RUN(a_word_and_a_proof_on_one_tick_both_count);
  RUN(a_starting_header_and_a_proof_on_one_tick_count_from_the_later);
  RUN(a_proof_beside_the_runs_own_start_counts_from_the_first_look);
  RUN(a_proof_under_a_stopping_header_is_not_kept_after_the_header_goes);
  RUN(a_proof_counts_from_the_first_look_and_nothing_ends_it_early);
  RUN(a_flapping_beat_gets_one_allowance_and_no_more);
  RUN(a_dropped_proof_does_not_spend_the_count);
  RUN(withheld_is_true_only_inside_the_bound_holding_and_not_stopping);
  RUN(withheld_needs_a_run_with_no_sign);
  RUN(a_cleared_word_alone_is_not_running_and_withheld_by_the_rule);
  RUN(a_clock_that_steps_back_withholds_nothing);
  return TEST_EXIT_CODE();
}
