// SPDX-License-Identifier: GPL-3.0-or-later
//
// The transport layout of ADR-0021 as this tree's compiler lays it out:
// garim_transport.h asserts every size and offset in its own trailer, so
// this file fails to compile, with the filter's flags and for each
// architecture, when the compiler disagrees with the Rust layout. What the
// header cannot assert about itself is checked here.
#include "garim_transport.h"

#include "check.h"
#include "identity.h"

#include <objbase.h>

#include <cstddef>
#include <cstdint>
#include <type_traits>

static_assert(std::is_same_v<decltype(GARIM_FRAMES_NAME[0]), const wchar_t &>,
              "the frames name is a wide string");
static_assert(std::is_same_v<decltype(GARIM_READERS_NAME[0]), const wchar_t &>,
              "the readers name is a wide string");
static_assert(std::is_same_v<decltype(GARIM_WAKE_NAME[0]), const wchar_t &>,
              "the wake name is a wide string");
static_assert(
    std::is_same_v<decltype(GARIM_CAMERA_CLSID_TEXT[0]), const wchar_t &>,
    "the CLSID's text is a wide string");
// Slot i's pixels start at FRAMES_HEADER_SIZE + i * SLOT_SIZE +
// SLOT_HEADER_SIZE in a mapping that starts on a page boundary.
static_assert((GARIM_FRAMES_HEADER_SIZE + GARIM_SLOT_HEADER_SIZE) % 64u == 0u,
              "the first slot's pixels are 64-byte aligned");
static_assert(GARIM_SLOT_SIZE % 64u == 0u,
              "every later slot's pixels are 64-byte aligned too");
static_assert(GARIM_SLOT_HEADER_SIZE % 64u == 0u,
              "a slot header keeps the pixels 64-byte aligned");
static_assert(GARIM_FRAMES_SECTION_SIZE == 11059456ull,
              "the frames section of ADR-0021");
static_assert(GARIM_READERS_SECTION_SIZE == 288ull,
              "the readers section of ADR-0021");
static_assert(GARIM_LAYOUT_VERSION == 2u,
              "the layout of ADR-0021's amendment of 2026-12-02");

namespace {

// The version digit in each name equals the layout version.
void names_carry_the_layout_version() {
  const wchar_t digit = static_cast<wchar_t>(L'0' + GARIM_LAYOUT_VERSION);
  const wchar_t *names[] = {GARIM_FRAMES_NAME, GARIM_READERS_NAME,
                            GARIM_WAKE_NAME};
  for (const wchar_t *name : names) {
    // "Local\GarimCamera." is 18 characters, then the digit and a dot.
    CHECK(name[18] == digit);
    CHECK(name[19] == L'.');
  }
}

// The CLSID's text in the generated header, which the host reads the
// registration by, names the GUID the filter registers and serves.
void the_clsid_text_is_the_filters_clsid() {
  CLSID parsed{};
  CHECK(CLSIDFromString(GARIM_CAMERA_CLSID_TEXT, &parsed) == NOERROR);
  CHECK(IsEqualCLSID(parsed, garim::kCameraClsid));
}

} // namespace

int main() {
  RUN(names_carry_the_layout_version);
  RUN(the_clsid_text_is_the_filters_clsid);
  return TEST_EXIT_CODE();
}
