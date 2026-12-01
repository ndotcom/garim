// SPDX-License-Identifier: GPL-3.0-or-later
//
// load_dll <path>: loads a built filter DLL the way COM would, without the
// registry: LoadLibrary, DllGetClassObject, one filter, its pin category,
// release everything, DllCanUnloadNow, FreeLibrary. Run from an ARM64 and an
// x64 process against the Arm64X DLL, and per architecture against x64 and
// x86. Exit 0 when every step passed, 1 otherwise, 64 for bad arguments.
//
// Spike part 2: it prints the file of the returned module and, before
// FreeLibrary, which of the forwarder's two targets the process loaded; after
// FreeLibrary it checks that neither the forwarder nor a target is still
// loaded.

#include "identity.h"

#include <windows.h>

#include <dshow.h>
#include <wrl/client.h>

#include <cstdio>

using Microsoft::WRL::ComPtr;

namespace {

const char *process_architecture() {
#if defined(_M_ARM64EC)
  return "arm64ec";
#elif defined(_M_ARM64)
  return "arm64";
#elif defined(_M_X64)
  return "x64";
#elif defined(_M_IX86)
  return "x86";
#else
  return "unknown";
#endif
}

bool step(const char *what, HRESULT hr) {
  std::printf("  %-34s 0x%08lx %s\n", what, static_cast<unsigned long>(hr),
              SUCCEEDED(hr) ? "ok" : "FAILED");
  return SUCCEEDED(hr);
}

// Everything that needs the DLL's objects, so they are released before
// DllCanUnloadNow is asked.
bool use_filter(HMODULE dll) {
  using GetClassObject = HRESULT(STDAPICALLTYPE *)(REFCLSID, REFIID, void **);
  auto get_class_object = reinterpret_cast<GetClassObject>(
      reinterpret_cast<void *>(GetProcAddress(dll, "DllGetClassObject")));
  if (get_class_object == nullptr) {
    std::printf("  DllGetClassObject not exported\n");
    return false;
  }
  ComPtr<IClassFactory> factory;
  if (!step("DllGetClassObject",
            get_class_object(garim::kCameraClsid, IID_PPV_ARGS(&factory)))) {
    return false;
  }
  ComPtr<IBaseFilter> filter;
  if (!step("CreateInstance(IBaseFilter)",
            factory->CreateInstance(nullptr, IID_PPV_ARGS(&filter)))) {
    return false;
  }
  ComPtr<IPin> pin;
  ComPtr<IKsPropertySet> props;
  if (!step("FindPin(Capture)", filter->FindPin(garim::kPinName, &pin)) ||
      !step("IPin -> IKsPropertySet", pin.As(&props))) {
    return false;
  }
  GUID category = GUID_NULL;
  DWORD returned = 0;
  HRESULT hr = props->Get(AMPROPSETID_Pin, AMPROPERTY_PIN_CATEGORY, nullptr, 0,
                          &category, sizeof(category), &returned);
  if (SUCCEEDED(hr) &&
      (category != PIN_CATEGORY_CAPTURE || returned != sizeof(GUID))) {
    hr = E_FAIL;
  }
  return step("pin category is PIN_CATEGORY_CAPTURE", hr);
}

constexpr const wchar_t *kForwarderFiles[] = {L"garim-camera-fwd.dll",
                                              L"garim-camera-arm64.dll",
                                              L"garim-camera-x64.dll"};

void print_loaded_forwarder_files() {
  for (const wchar_t *name : kForwarderFiles) {
    wchar_t path[MAX_PATH] = L"";
    const HMODULE module = GetModuleHandleW(name);
    if (module != nullptr) {
      GetModuleFileNameW(module, path, MAX_PATH);
      std::printf("  loaded: %ls\n", path);
    }
  }
}

// After FreeLibrary: none of the spike's forwarder files may stay loaded.
bool nothing_left_loaded() {
  bool ok = true;
  for (const wchar_t *name : kForwarderFiles) {
    if (GetModuleHandleW(name) != nullptr) {
      std::printf("  %-34ls still loaded FAILED\n", name);
      ok = false;
    }
  }
  return ok;
}

} // namespace

int wmain(int argc, wchar_t **argv) {
  if (argc != 2) {
    std::printf("usage: load_dll <path to garim-camera-*.dll>\n");
    return 64;
  }
  std::printf("load_dll: %s process, %ls\n", process_architecture(), argv[1]);
  if (FAILED(CoInitializeEx(nullptr, COINIT_MULTITHREADED))) {
    return 1;
  }
  bool ok = false;
  HMODULE dll = LoadLibraryExW(argv[1], nullptr, LOAD_WITH_ALTERED_SEARCH_PATH);
  if (dll == nullptr) {
    step("LoadLibrary", HRESULT_FROM_WIN32(GetLastError()));
  } else {
    step("LoadLibrary", S_OK);
    wchar_t loaded[MAX_PATH] = L"?";
    GetModuleFileNameW(dll, loaded, MAX_PATH);
    std::printf("  module: %ls\n", loaded);
    ok = use_filter(dll);
    print_loaded_forwarder_files();
    using CanUnloadNow = HRESULT(STDAPICALLTYPE *)();
    auto can_unload = reinterpret_cast<CanUnloadNow>(
        reinterpret_cast<void *>(GetProcAddress(dll, "DllCanUnloadNow")));
    const HRESULT unload = can_unload == nullptr ? E_FAIL : can_unload();
    std::printf("  %-34s 0x%08lx %s\n", "DllCanUnloadNow after release",
                static_cast<unsigned long>(unload),
                unload == S_OK ? "ok" : "FAILED");
    ok = ok && unload == S_OK;
    ok = step("FreeLibrary",
              FreeLibrary(dll) ? S_OK : HRESULT_FROM_WIN32(GetLastError())) &&
         ok;
    ok = nothing_left_loaded() && ok;
  }
  CoUninitialize();
  std::printf("load_dll: %s\n", ok ? "ok" : "FAILED");
  return ok ? 0 : 1;
}
