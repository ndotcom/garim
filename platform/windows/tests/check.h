// SPDX-License-Identifier: GPL-3.0-or-later
//
// The unit tests' only assertion: CHECK(cond) prints file, line and
// expression when it fails and marks the program failed; it does not stop
// the test. Plain assert is not used because Release builds define NDEBUG.
// No test framework: about ten tests do not justify a dependency.
#pragma once

#include <cstdio>

namespace garim::test {
inline int failures = 0;
}

#define CHECK(cond)                                                            \
  do {                                                                         \
    if (!(cond)) {                                                             \
      std::printf("%s:%d: CHECK failed: %s\n", __FILE__, __LINE__, #cond);     \
      ++garim::test::failures;                                                 \
    }                                                                          \
  } while (false)

// Runs one named test function and prints its result.
#define RUN(fn)                                                                \
  do {                                                                         \
    const int before = garim::test::failures;                                  \
    fn();                                                                      \
    std::printf("%s: %s\n", #fn,                                               \
                garim::test::failures == before ? "ok" : "FAILED");            \
  } while (false)

#define TEST_EXIT_CODE() (garim::test::failures == 0 ? 0 : 1)
