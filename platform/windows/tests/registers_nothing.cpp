// SPDX-License-Identifier: GPL-3.0-or-later
//
// registers_nothing.dll: a COM server whose DllRegisterServer and
// DllUnregisterServer report success and write nothing. The installer's
// tests stage it in place of the native filter to prove that Setup reads
// the registration back instead of trusting regsvr32's exit code. It serves
// no class.

#include <windows.h>

STDAPI DllGetClassObject(REFCLSID, REFIID, void **object) {
  if (object != nullptr) {
    *object = nullptr;
  }
  return CLASS_E_CLASSNOTAVAILABLE;
}

STDAPI DllCanUnloadNow() { return S_OK; }

STDAPI DllRegisterServer() { return S_OK; }

STDAPI DllUnregisterServer() { return S_OK; }
