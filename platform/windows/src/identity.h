// SPDX-License-Identifier: GPL-3.0-or-later
//
// What identifies this development camera to Windows and to applications, in
// one place. The CLSID is a development one: the product filter takes a new
// one, so a development build left registered somewhere cannot shadow it.
#pragma once

#include <windows.h>

namespace garim {

// {BD570375-D715-4A48-BE3A-45C3C14A4FC7}
inline constexpr CLSID kCameraClsid = {
    0xbd570375,
    0xd715,
    0x4a48,
    {0xbe, 0x3a, 0x45, 0xc3, 0xc1, 0x4a, 0x4f, 0xc7}};
inline constexpr wchar_t kCameraClsidString[] =
    L"{BD570375-D715-4A48-BE3A-45C3C14A4FC7}";

inline constexpr wchar_t kFriendlyName[] = L"Garim Camera";

// Chromium takes `DevicePath` as the device id when the value exists; the same
// value in both registry views gives one stable id per machine.
inline constexpr wchar_t kDevicePath[] = L"garim-camera";

inline constexpr wchar_t kPinName[] = L"Capture";

} // namespace garim
