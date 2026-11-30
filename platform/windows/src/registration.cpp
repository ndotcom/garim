// SPDX-License-Identifier: GPL-3.0-or-later
//
// Written from Microsoft's documentation of IFilterMapper2::RegisterFilter,
// REGFILTER2 and REGFILTERPINS2. Precedents: REGFILTER2 version 2 with the
// pin category, as akvirtualcamera registers (plugininterface.cpp); the
// three subtypes are this filter's own choice; DevicePath written after
// RegisterFilter, as Unity Capture does; HKLM rather than HKCR, as OBS's
// install script checks.

#include "registration.h"

#include "com_util.h"
#include "identity.h"
#include "media_types.h"

#include <uuids.h>

#include <cwchar>

namespace garim {

namespace {

constexpr wchar_t kClassesClsid[] = L"SOFTWARE\\Classes\\CLSID";

HRESULT from_status(LSTATUS status) noexcept {
  return status == ERROR_SUCCESS ? S_OK : HRESULT_FROM_WIN32(status);
}

HRESULT set_string(HKEY key, const wchar_t *name,
                   const wchar_t *value) noexcept {
  const DWORD bytes = static_cast<DWORD>((wcslen(value) + 1) * sizeof(wchar_t));
  return from_status(RegSetValueExW(
      key, name, 0, REG_SZ, reinterpret_cast<const BYTE *>(value), bytes));
}

HRESULT open_classes_clsid(RegKey &key) noexcept {
  return from_status(RegCreateKeyExW(HKEY_LOCAL_MACHINE, kClassesClsid, 0,
                                     nullptr, 0, KEY_ALL_ACCESS, nullptr,
                                     key.put(), nullptr));
}

// regsvr32 initialises COM itself, so CoInitializeEx answers S_FALSE, or
// RPC_E_CHANGED_MODE when a caller chose the other apartment; COM is usable
// in all three cases.
bool com_usable(const CoInit &com) noexcept {
  return SUCCEEDED(com.result()) || com.result() == RPC_E_CHANGED_MODE;
}

HRESULT register_filter() noexcept {
  ComPtr<IFilterMapper2> mapper;
  HRESULT hr = CoCreateInstance(CLSID_FilterMapper2, nullptr,
                                CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&mapper));
  if (FAILED(hr)) {
    return hr;
  }
  REGPINTYPES types[kFormats.size()];
  for (size_t i = 0; i < kFormats.size(); ++i) {
    types[i] = {&MEDIATYPE_Video, &kFormats[i].subtype};
  }
  REGFILTERPINS2 pin{};
  pin.dwFlags = REG_PINFLAG_B_OUTPUT;
  pin.cInstances = 1;
  pin.nMediaTypes = static_cast<UINT>(kFormats.size());
  pin.lpMediaType = types;
  pin.clsPinCategory = &PIN_CATEGORY_CAPTURE;
  REGFILTER2 filter{};
  filter.dwVersion = 2;
  filter.dwMerit = MERIT_DO_NOT_USE;
  filter.cPins2 = 1;
  filter.rgPins2 = &pin;
  return mapper->RegisterFilter(kCameraClsid, kFriendlyName, nullptr,
                                &CLSID_VideoInputDeviceCategory, nullptr,
                                &filter);
}

HRESULT write_device_path() noexcept {
  wchar_t category[64];
  if (StringFromGUID2(CLSID_VideoInputDeviceCategory, category,
                      _countof(category)) == 0) {
    return E_UNEXPECTED;
  }
  wchar_t path[160];
  swprintf_s(path, L"%s\\%s\\Instance\\%s", kClassesClsid, category,
             kCameraClsidString);
  RegKey key;
  HRESULT hr = from_status(
      RegOpenKeyExW(HKEY_LOCAL_MACHINE, path, 0, KEY_SET_VALUE, key.put()));
  if (SUCCEEDED(hr)) {
    hr = set_string(key.get(), L"DevicePath", kDevicePath);
  }
  return hr;
}

HRESULT unregister_filter() noexcept {
  ComPtr<IFilterMapper2> mapper;
  HRESULT hr = CoCreateInstance(CLSID_FilterMapper2, nullptr,
                                CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&mapper));
  if (FAILED(hr)) {
    return hr;
  }
  hr = mapper->UnregisterFilter(&CLSID_VideoInputDeviceCategory, nullptr,
                                kCameraClsid);
  // Not registered is what removal wants.
  if (hr == HRESULT_FROM_WIN32(ERROR_FILE_NOT_FOUND) ||
      hr == HRESULT_FROM_WIN32(ERROR_PATH_NOT_FOUND)) {
    hr = S_OK;
  }
  return hr;
}

} // namespace

HRESULT write_server_keys(HKEY clsid_root, const wchar_t *dll_path) noexcept {
  RegKey clsid;
  HRESULT hr = from_status(RegCreateKeyExW(clsid_root, kCameraClsidString, 0,
                                           nullptr, 0, KEY_ALL_ACCESS, nullptr,
                                           clsid.put(), nullptr));
  if (SUCCEEDED(hr)) {
    hr = set_string(clsid.get(), nullptr, kFriendlyName);
  }
  RegKey server;
  if (SUCCEEDED(hr)) {
    hr = from_status(RegCreateKeyExW(clsid.get(), L"InprocServer32", 0, nullptr,
                                     0, KEY_ALL_ACCESS, nullptr, server.put(),
                                     nullptr));
  }
  if (SUCCEEDED(hr)) {
    hr = set_string(server.get(), nullptr, dll_path);
  }
  if (SUCCEEDED(hr)) {
    hr = set_string(server.get(), L"ThreadingModel", L"Both");
  }
  return hr;
}

HRESULT remove_server_keys(HKEY clsid_root) noexcept {
  const LSTATUS status = RegDeleteTreeW(clsid_root, kCameraClsidString);
  return status == ERROR_FILE_NOT_FOUND ? S_OK : from_status(status);
}

HRESULT register_server(const wchar_t *dll_path) noexcept {
  RegKey root;
  HRESULT hr = open_classes_clsid(root);
  if (SUCCEEDED(hr)) {
    hr = write_server_keys(root.get(), dll_path);
  }
  if (SUCCEEDED(hr)) {
    CoInit com(COINIT_APARTMENTTHREADED);
    hr = com_usable(com) ? register_filter() : com.result();
    if (SUCCEEDED(hr)) {
      hr = write_device_path();
    }
    if (FAILED(hr) && com_usable(com)) {
      unregister_filter();
    }
  }
  if (FAILED(hr) && root.get() != nullptr) {
    remove_server_keys(root.get());
  }
  debug_log(L"register %s: 0x%08lx", dll_path, static_cast<unsigned long>(hr));
  return hr;
}

HRESULT unregister_server() noexcept {
  HRESULT hr = S_OK;
  {
    CoInit com(COINIT_APARTMENTTHREADED);
    hr = com_usable(com) ? unregister_filter() : com.result();
  }
  RegKey root;
  HRESULT keys = from_status(RegOpenKeyExW(HKEY_LOCAL_MACHINE, kClassesClsid, 0,
                                           KEY_ALL_ACCESS, root.put()));
  if (SUCCEEDED(keys)) {
    keys = remove_server_keys(root.get());
  }
  if (SUCCEEDED(hr)) {
    hr = keys;
  }
  debug_log(L"unregister: 0x%08lx", static_cast<unsigned long>(hr));
  return hr;
}

} // namespace garim
