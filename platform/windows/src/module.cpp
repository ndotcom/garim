// SPDX-License-Identifier: GPL-3.0-or-later
//
// The object count, the words of starting the host, the class factory and
// the four exports. DllMain only keeps the instance handle: nothing else is
// safe under the loader lock.

#include "module.h"

#include "com_util.h"
#include "filter.h"
#include "identity.h"
#include "registration.h"

#include <olectl.h>

#include <atomic>
#include <new>

namespace garim {

namespace {

std::atomic<long> g_objects{0};
std::atomic<long> g_locks{0}; // IClassFactory::LockServer(TRUE) not undone
HINSTANCE g_instance = nullptr;

class ClassFactory final : public IClassFactory {
public:
  STDMETHODIMP QueryInterface(REFIID iid, void **out) noexcept override {
    if (out == nullptr) {
      return E_POINTER;
    }
    if (iid == IID_IUnknown || iid == IID_IClassFactory) {
      *out = static_cast<IClassFactory *>(this);
      AddRef();
      return S_OK;
    }
    *out = nullptr;
    return E_NOINTERFACE;
  }
  STDMETHODIMP_(ULONG) AddRef() noexcept override { return ++refs_; }
  STDMETHODIMP_(ULONG) Release() noexcept override {
    const ULONG left = --refs_;
    if (left == 0) {
      delete this;
    }
    return left;
  }

  STDMETHODIMP CreateInstance(IUnknown *outer, REFIID iid,
                              void **out) noexcept override {
    if (out == nullptr) {
      return E_POINTER;
    }
    *out = nullptr;
    if (outer != nullptr) {
      return CLASS_E_NOAGGREGATION;
    }
    Filter *filter = Filter::create();
    if (filter == nullptr) {
      return E_OUTOFMEMORY;
    }
    const HRESULT hr = filter->QueryInterface(iid, out);
    filter->Release();
    return hr;
  }
  // Locks are counted apart from objects, and an unlock without a lock is
  // ignored, so an unbalanced caller cannot cancel a live object's count.
  STDMETHODIMP LockServer(BOOL lock) noexcept override {
    if (lock) {
      ++g_locks;
      return S_OK;
    }
    long held = g_locks.load();
    while (held > 0 && !g_locks.compare_exchange_weak(held, held - 1)) {
    }
    return S_OK;
  }

private:
  ModuleRef module_ref_;
  std::atomic<ULONG> refs_{1};
};

} // namespace

std::atomic<uint64_t> g_start_pacing{0};
std::atomic<uint64_t> g_start_under_way{0};

void module_lock() noexcept { ++g_objects; }
void module_unlock() noexcept { --g_objects; }
HINSTANCE module_instance() noexcept { return g_instance; }

} // namespace garim

BOOL WINAPI DllMain(HINSTANCE instance, DWORD reason, LPVOID) {
  if (reason == DLL_PROCESS_ATTACH) {
    // No DisableThreadLibraryCalls: Microsoft says a DLL linked to the
    // static CRT must not call it.
    garim::g_instance = instance;
  }
  return TRUE;
}

STDAPI DllGetClassObject(REFCLSID clsid, REFIID iid, LPVOID *out) {
  if (out == nullptr) {
    return E_POINTER;
  }
  *out = nullptr;
  if (clsid != garim::kCameraClsid) {
    return CLASS_E_CLASSNOTAVAILABLE;
  }
  auto *factory = new (std::nothrow) garim::ClassFactory();
  if (factory == nullptr) {
    return E_OUTOFMEMORY;
  }
  const HRESULT hr = factory->QueryInterface(iid, out);
  factory->Release();
  return hr;
}

STDAPI DllCanUnloadNow() {
  return garim::g_objects.load() == 0 && garim::g_locks.load() == 0 ? S_OK
                                                                    : S_FALSE;
}

STDAPI DllRegisterServer() {
  wchar_t path[MAX_PATH];
  const DWORD length =
      GetModuleFileNameW(garim::module_instance(), path, MAX_PATH);
  if (length == 0 || length >= MAX_PATH) {
    return E_FAIL;
  }
  return garim::register_server(path);
}

STDAPI DllUnregisterServer() { return garim::unregister_server(); }
