// SPDX-License-Identifier: GPL-3.0-or-later
//
// What identifies Garim Camera to Windows and to applications, in one place.
// The CLSID is the product's, one for every architecture, fixed for good
// (ADR-0021). Its text comes from the generated transport header, where the
// host's registration check reads it too; the GUID is written out here because
// COM needs it at compile time, and transport_layout_test checks that the two
// are the same CLSID.
#pragma once

#include <windows.h>

#include "garim_transport.h"

namespace garim {

// {D75DA6C3-A8AB-4E26-A7D9-52FCAD776E24}
inline constexpr CLSID kCameraClsid = {
    0xd75da6c3,
    0xa8ab,
    0x4e26,
    {0xa7, 0xd9, 0x52, 0xfc, 0xad, 0x77, 0x6e, 0x24}};
inline constexpr wchar_t kCameraClsidString[] = GARIM_CAMERA_CLSID_TEXT;
// registration.cpp deletes CLSID\<this text> with its subkeys; a
// text of another length could name another key, an empty one the
// class root's subkeys.
static_assert(sizeof(kCameraClsidString) / sizeof(kCameraClsidString[0]) == 39,
              "the class id text is 38 characters");

inline constexpr wchar_t kFriendlyName[] = L"Garim Camera";

// Chromium takes `DevicePath` as the device id when the value exists; the same
// value in both registry views gives one stable id per machine.
inline constexpr wchar_t kDevicePath[] = L"garim-camera";

inline constexpr wchar_t kPinName[] = L"Capture";

} // namespace garim
