// SPDX-License-Identifier: GPL-3.0-or-later
//
// The identity table of spike part 2: four variants that Windows and every
// consumer must see as four different cameras, and variant 0 still part 1's
// camera. Runs in every tree, whatever GARIM_VARIANT it was built with.

#include "check.h"
#include "identity.h"

#include <objbase.h>

#include <cwchar>

using namespace garim;

namespace {

// The CLSID and its string form must name the same class: registration
// writes the string, DllGetClassObject compares the binary one.
bool string_matches(const Identity &id) {
  wchar_t text[64] = {};
  return StringFromGUID2(id.clsid, text, _countof(text)) > 0 &&
         _wcsicmp(text, id.clsid_string) == 0;
}

void variants_differ_in_clsid_name_and_device_path() {
  constexpr size_t count = _countof(kIdentities);
  static_assert(count == 4, "four identities");
  for (size_t i = 0; i < count; ++i) {
    CHECK(string_matches(kIdentities[i]));
    for (size_t j = i + 1; j < count; ++j) {
      CHECK(kIdentities[i].clsid != kIdentities[j].clsid);
      CHECK(_wcsicmp(kIdentities[i].clsid_string,
                     kIdentities[j].clsid_string) != 0);
      CHECK(wcscmp(kIdentities[i].friendly_name,
                   kIdentities[j].friendly_name) != 0);
      CHECK(wcscmp(kIdentities[i].device_path, kIdentities[j].device_path) !=
            0);
    }
    if (i > 0) {
      // A consumer matching "Garim Camera" by prefix must not take a spike
      // variant for part 1's camera.
      CHECK(wcsncmp(kIdentities[i].friendly_name, L"Garim Camera", 12) != 0);
    }
  }
}

void variant_zero_is_part_ones_identity() {
  const Identity &zero = kIdentities[0];
  constexpr CLSID part_one = {0xbd570375,
                              0xd715,
                              0x4a48,
                              {0xbe, 0x3a, 0x45, 0xc3, 0xc1, 0x4a, 0x4f, 0xc7}};
  CHECK(zero.clsid == part_one);
  CHECK(wcscmp(zero.clsid_string, L"{BD570375-D715-4A48-BE3A-45C3C14A4FC7}") ==
        0);
  CHECK(wcscmp(zero.friendly_name, L"Garim Camera") == 0);
  CHECK(wcscmp(zero.device_path, L"garim-camera") == 0);
}

// What the rest of the code uses is the row this tree was built for.
void the_selected_identity_is_the_built_variant() {
  const Identity &built = kIdentities[GARIM_VARIANT];
  CHECK(kCameraClsid == built.clsid);
  CHECK(wcscmp(kCameraClsidString, built.clsid_string) == 0);
  CHECK(wcscmp(kFriendlyName, built.friendly_name) == 0);
  CHECK(wcscmp(kDevicePath, built.device_path) == 0);
  std::printf("built variant %d: %ls\n", GARIM_VARIANT, kFriendlyName);
}

} // namespace

int main() {
  RUN(variants_differ_in_clsid_name_and_device_path);
  RUN(variant_zero_is_part_ones_identity);
  RUN(the_selected_identity_is_the_built_variant);
  return TEST_EXIT_CODE();
}
