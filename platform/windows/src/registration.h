// SPDX-License-Identifier: GPL-3.0-or-later
//
// Self-registration (regsvr32). The keys land in the registry view of the
// process doing the writing: the native regsvr32 writes the 64-bit view, the
// one in SysWOW64 the 32-bit view (WOW6432Node). No KEY_WOW64_* flag is used.
// Elsewhere the filter writes nothing. It reads no value either while it
// does not start the host; the step in host_start.h would read one, the
// host's path (read_host_path).
#pragma once

#include <windows.h>

namespace garim {

// Under `clsid_root` (HKLM\SOFTWARE\Classes\CLSID in use; a test key in the
// tests) writes {clsid} with the default value "Garim Camera" and
// {clsid}\InprocServer32 with the default value `dll_path` and
// ThreadingModel "Both". HKLM rather than HKCR, which can land in HKCU.
HRESULT write_server_keys(HKEY clsid_root, const wchar_t *dll_path) noexcept;

// Deletes {clsid} and everything under it from `clsid_root`. A missing key
// is success, so removal can run twice.
HRESULT remove_server_keys(HKEY clsid_root) noexcept;

// DllRegisterServer: the server keys, the filter in the video input device
// category through IFilterMapper2, then DevicePath on its Instance key. Any
// failure undoes every step and returns the first failing HRESULT.
HRESULT register_server(const wchar_t *dll_path) noexcept;

// DllUnregisterServer: the category entry, then the server keys. Missing
// entries are success.
HRESULT unregister_server() noexcept;

} // namespace garim
