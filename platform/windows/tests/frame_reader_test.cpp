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

struct Rig {
  test::FakeSection fake;
  uint8_t *view = fake.bytes();
  uint64_t now = 1000000000;
  Clock clock{read_clock, this, kFrequency};
  ReaderState state;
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
    return read_tick(view, Format::I420, dst.data(), state, clock, kAllowance,
                     seam, this);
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
  rig.now += kAllowance;
  CHECK(absent_tick(rig.state, rig.clock, kAllowance) ==
        Delivered::NotRunning); // the allowance is over, latched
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

// Until the drawing of issue #163 exists, both kinds are the neutral frame:
// whoever adds that drawing sets the allowance from measurement.
void neutral_while_starting_then_not_running_after_the_allowance() {
  Rig rig(GARIM_HOST_STARTING);
  TickResult r = rig.tick();
  CHECK(r.delivered == Delivered::Neutral && !r.keep_open);
  CHECK(rig.dst_is_neutral());
  rig.now += kAllowance - 1;
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.now += 1;
  r = rig.tick();
  CHECK(r.delivered == Delivered::NotRunning);
  CHECK(rig.dst_is_neutral()); // issue #163: same pixels until it lands
}

void starting_held_for_ever_gives_not_running_after_the_allowance_across_reopens() {
  Rig rig(GARIM_HOST_STARTING);
  CHECK(rig.tick().delivered == Delivered::Neutral);
  rig.now += 1000000;
  CHECK(absent_tick(rig.state, rig.clock, kAllowance) == Delivered::Neutral);
  rig.now += kAllowance;
  CHECK(rig.tick().delivered == Delivered::NotRunning);
  // A new section that says "starting" again does not bring Neutral back.
  Rig again(GARIM_HOST_STARTING);
  again.now = rig.now;
  again.state = rig.state;
  CHECK(again.tick().delivered == Delivered::NotRunning);
  again.now += 1;
  CHECK(absent_tick(again.state, again.clock, kAllowance) ==
        Delivered::NotRunning);
}

void a_host_never_seen_starting_gives_not_running() {
  Rig rig;
  CHECK(rig.tick().delivered == Delivered::NotRunning);
  ReaderState fresh;
  CHECK(absent_tick(fresh, rig.clock, kAllowance) == Delivered::NotRunning);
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
  return TEST_EXIT_CODE();
}
