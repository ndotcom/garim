// SPDX-License-Identifier: GPL-3.0-or-later
//
// The header verdict against garim-vcam's seed corpus (the same verdict as
// the Rust check for every seed), and the freshness arithmetic at its edges.

#include "check.h"
#include "garim_transport.h"
#include "section_check.h"
#include "test_section.h"

#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <iterator>
#include <string>
#include <vector>

using namespace garim;

namespace {

std::string seeds_dir() {
  char value[1024] = {};
  size_t length = 0;
  if (getenv_s(&length, value, "GARIM_SEEDS_DIR") != 0 || length == 0) {
    return "";
  }
  return value;
}

std::vector<uint8_t> read_file(const std::string &path) {
  std::ifstream in(path, std::ios::binary);
  return {std::istreambuf_iterator<char>(in), std::istreambuf_iterator<char>()};
}

// Each line of windows_frames_header.verdicts: a seed's name and the Rust
// verdict ("ok" or the HeaderFault's name). Each seed: the section length
// (8 bytes, little-endian), then the header bytes.
void the_seed_verdicts_hold() {
  const std::string dir = seeds_dir();
  CHECK(!dir.empty()); // CMake passes it; a missing corpus fails loudly
  std::ifstream verdicts(dir + "/windows_frames_header.verdicts");
  CHECK(verdicts.good());
  std::string name;
  std::string expected;
  int seeds = 0;
  while (verdicts >> name >> expected) {
    const std::vector<uint8_t> seed =
        read_file(dir + "/windows_frames_header/" + name);
    CHECK(seed.size() >= 8);
    if (seed.size() < 8) {
      continue;
    }
    uint64_t section_len = 0;
    for (int i = 7; i >= 0; --i) {
      section_len = section_len << 8 | seed[static_cast<size_t>(i)];
    }
    const char *got = verdict_name(
        check_frames_header(seed.data() + 8, seed.size() - 8, section_len));
    if (expected != got) {
      std::printf("  seed %s: expected %s, got %s\n", name.c_str(),
                  expected.c_str(), got);
    }
    CHECK(expected == got);
    ++seeds;
  }
  CHECK(seeds >= 18);
}

void a_section_of_another_layout_is_refused() {
  test::FakeSection fake;
  uint8_t *view = fake.bytes();
  test::write_header(view, GARIM_HOST_RUNNING);
  CHECK(check_frames_header(view, GARIM_FRAMES_HEADER_SIZE,
                            GARIM_FRAMES_SECTION_SIZE) ==
        HeaderVerdict::Accept);
  test::store32(view, GARIM_FRAMES_OFFSET_LAYOUT_VERSION,
                GARIM_LAYOUT_VERSION + 1u);
  CHECK(check_frames_header(view, GARIM_FRAMES_HEADER_SIZE,
                            GARIM_FRAMES_SECTION_SIZE) ==
        HeaderVerdict::LayoutVersion);
  test::write_header(view, GARIM_HOST_RUNNING);
  test::store32(view, GARIM_FRAMES_OFFSET_WIDTH, 1920);
  CHECK(check_frames_header(view, GARIM_FRAMES_HEADER_SIZE,
                            GARIM_FRAMES_SECTION_SIZE) == HeaderVerdict::Width);
  // A header not yet finished: the host stores the magic last.
  test::write_header(view, GARIM_HOST_STARTING);
  test::store32(view, GARIM_FRAMES_OFFSET_MAGIC, 0);
  CHECK(check_frames_header(view, GARIM_FRAMES_HEADER_SIZE,
                            GARIM_FRAMES_SECTION_SIZE) == HeaderVerdict::Magic);
  // A full header in a section too small for the slots.
  test::write_header(view, GARIM_HOST_RUNNING);
  CHECK(check_frames_header(view, GARIM_FRAMES_HEADER_SIZE,
                            GARIM_FRAMES_SECTION_SIZE - 1) ==
        HeaderVerdict::SectionSize);
}

void a_frame_older_than_the_limit_is_stale() {
  const uint64_t limit = 1000;
  CHECK(is_fresh(5000, 5000, limit));
  CHECK(is_fresh(5000, 5000 + limit - 1, limit));
  CHECK(!is_fresh(5000, 5000 + limit, limit));
  CHECK(!is_fresh(0, UINT64_MAX, limit));
}

void a_stamp_in_the_future_is_discarded() {
  const uint64_t limit = 1000;
  CHECK(is_fresh(5001, 5000, limit));  // one count ahead: age 0
  CHECK(!is_fresh(5002, 5000, limit)); // two ahead: discarded
  CHECK(!is_fresh(UINT64_MAX, 0, limit));
}

void limit_ticks_for_common_frequencies() {
  CHECK(limit_ticks(10000000) == 3330000); // 10 MHz
  CHECK(limit_ticks(24000000) == 7992000); // 24 MHz (ARM64 counters)
  CHECK(limit_ticks(3579545) == 1191988);  // 3.58 MHz (ACPI PM timer)
  CHECK(limit_ticks(1000) == 333);         // exact at the ms
  CHECK(limit_ticks(1ull << 53) ==
        (1ull << 53) / 1000 * 333 + (1ull << 53) % 1000 * 333 / 1000);
}

} // namespace

int main() {
  RUN(the_seed_verdicts_hold);
  RUN(a_section_of_another_layout_is_refused);
  RUN(a_frame_older_than_the_limit_is_stale);
  RUN(a_stamp_in_the_future_is_discarded);
  RUN(limit_ticks_for_common_frequencies);
  return TEST_EXIT_CODE();
}
