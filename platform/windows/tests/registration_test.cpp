// SPDX-License-Identifier: GPL-3.0-or-later
//
// The COM server keys, written under a per-process test key in HKCU instead
// of HKLM\SOFTWARE\Classes\CLSID: exactly the values regsvr32 would write,
// and nothing left after removal. Needs no elevation and never touches the
// machine's registration.

#include "check.h"
#include "com_util.h"
#include "identity.h"
#include "registration.h"

#include <cwchar>
#include <string>

using namespace garim;

namespace {

std::wstring read_string(HKEY root, const wchar_t *subkey,
                         const wchar_t *value) {
  wchar_t data[MAX_PATH] = {};
  DWORD size = sizeof(data);
  DWORD type = 0;
  const LSTATUS status =
      RegGetValueW(root, subkey, value, RRF_RT_ANY, &type, data, &size);
  if (status != ERROR_SUCCESS || type != REG_SZ) {
    return L"<missing>";
  }
  return data;
}

DWORD count_subkeys(HKEY key) {
  DWORD subkeys = 99;
  DWORD values = 99;
  RegQueryInfoKeyW(key, nullptr, nullptr, nullptr, &subkeys, nullptr, nullptr,
                   &values, nullptr, nullptr, nullptr, nullptr);
  return subkeys + values;
}

void server_keys_under_test_root() {
  wchar_t root_path[64];
  swprintf_s(root_path, L"Software\\Garim\\test-%lu", GetCurrentProcessId());
  RegKey root;
  CHECK(RegCreateKeyExW(HKEY_CURRENT_USER, root_path, 0, nullptr, 0,
                        KEY_ALL_ACCESS, nullptr, root.put(),
                        nullptr) == ERROR_SUCCESS);
  const wchar_t *dll = L"C:\\Program Files\\Garim\\garim-camera-arm64x.dll";
  CHECK(write_server_keys(root.get(), dll) == S_OK);

  const std::wstring clsid = kCameraClsidString;
  const std::wstring server = clsid + L"\\InprocServer32";
  CHECK(read_string(root.get(), clsid.c_str(), nullptr) == kFriendlyName);
  CHECK(read_string(root.get(), server.c_str(), nullptr) == dll);
  CHECK(read_string(root.get(), server.c_str(), L"ThreadingModel") == L"Both");
  {
    // Exactly: one subkey under the root, {clsid} holds one value and one
    // subkey, InprocServer32 holds two values.
    CHECK(count_subkeys(root.get()) == 1);
    RegKey key;
    CHECK(RegOpenKeyExW(root.get(), clsid.c_str(), 0, KEY_READ, key.put()) ==
          ERROR_SUCCESS);
    CHECK(count_subkeys(key.get()) == 2);
    RegKey inproc;
    CHECK(RegOpenKeyExW(root.get(), server.c_str(), 0, KEY_READ,
                        inproc.put()) == ERROR_SUCCESS);
    CHECK(count_subkeys(inproc.get()) == 2);
  }

  CHECK(remove_server_keys(root.get()) == S_OK);
  CHECK(count_subkeys(root.get()) == 0);
  CHECK(remove_server_keys(root.get()) == S_OK); // twice is fine

  RegKey parent;
  if (RegOpenKeyExW(HKEY_CURRENT_USER, L"Software\\Garim", 0, KEY_ALL_ACCESS,
                    parent.put()) == ERROR_SUCCESS) {
    RegDeleteTreeW(parent.get(), root_path + wcslen(L"Software\\Garim\\"));
    if (count_subkeys(parent.get()) == 0) {
      RegDeleteKeyW(HKEY_CURRENT_USER, L"Software\\Garim");
    }
  }
}

} // namespace

int main() {
  RUN(server_keys_under_test_root);
  return TEST_EXIT_CODE();
}
