// SPDX-License-Identifier: GPL-3.0-or-later
//
// What identifies the spike's camera to Windows and to applications, in one
// place. The CLSIDs are for the spike only: the product filter takes a new
// one, so a spike build left registered somewhere cannot shadow it.
//
// Spike part 2 builds the same filter under four identities, chosen per tree
// by GARIM_VARIANT (CMakeLists.txt): 0 is part 1's camera; 1 and 2 are a
// plain ARM64 and a plain x64 camera registered side by side, to see what
// each consumer lists and can load (ADR-0009); 3 is the camera behind the
// Arm64X forwarder DLL. No name starts with another's, so a consumer that
// matches by prefix cannot confuse them.
#pragma once

#include <windows.h>

#ifndef GARIM_VARIANT
#error "GARIM_VARIANT is set by CMakeLists.txt"
#endif

namespace garim {

struct Identity {
  CLSID clsid;
  const wchar_t *clsid_string;
  const wchar_t *friendly_name;
  // Chromium takes `DevicePath` as the device id when the value exists; the
  // same value in both registry views gives one stable id per machine.
  const wchar_t *device_path;
};

inline constexpr Identity kIdentities[] = {
    {{0xbd570375,
      0xd715,
      0x4a48,
      {0xbe, 0x3a, 0x45, 0xc3, 0xc1, 0x4a, 0x4f, 0xc7}},
     L"{BD570375-D715-4A48-BE3A-45C3C14A4FC7}",
     L"Garim Camera",
     L"garim-camera"},
    {{0x4cca4be0,
      0xdad0,
      0x44ab,
      {0xab, 0xe5, 0xd9, 0x55, 0xab, 0xb6, 0xaf, 0xaa}},
     L"{4CCA4BE0-DAD0-44AB-ABE5-D955ABB6AFAA}",
     L"Garim Spike ARM64",
     L"garim-spike-arm64"},
    {{0x6b147d05,
      0xc1c0,
      0x4014,
      {0x92, 0xbe, 0xcb, 0x77, 0xfc, 0x59, 0x0e, 0xa7}},
     L"{6B147D05-C1C0-4014-92BE-CB77FC590EA7}",
     L"Garim Spike x64",
     L"garim-spike-x64"},
    {{0xcc962e2f,
      0x3276,
      0x4f13,
      {0xa5, 0x51, 0xc6, 0x9d, 0xa4, 0x04, 0x79, 0x21}},
     L"{CC962E2F-3276-4F13-A551-C69DA4047921}",
     L"Garim Spike Forwarder",
     L"garim-spike-forwarder"},
};

static_assert(GARIM_VARIANT >= 0 &&
                  GARIM_VARIANT < sizeof(kIdentities) / sizeof(kIdentities[0]),
              "GARIM_VARIANT names no row of kIdentities");

inline constexpr CLSID kCameraClsid = kIdentities[GARIM_VARIANT].clsid;
inline constexpr const wchar_t *kCameraClsidString =
    kIdentities[GARIM_VARIANT].clsid_string;
inline constexpr const wchar_t *kFriendlyName =
    kIdentities[GARIM_VARIANT].friendly_name;
inline constexpr const wchar_t *kDevicePath =
    kIdentities[GARIM_VARIANT].device_path;

inline constexpr wchar_t kPinName[] = L"Capture";

} // namespace garim
