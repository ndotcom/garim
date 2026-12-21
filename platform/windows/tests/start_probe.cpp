// SPDX-License-Identifier: GPL-3.0-or-later
//
// garim-start-probe.dll: host_start_test's stand-in for the filter's DLL,
// so the product's whole read runs with a module path that is a DLL's and
// not the test executable's. It links the filter's code (whose DllMain
// stores the instance) and exports this one function, and no registration
// entry (no .def): it is never registered and never ships.

#include "host_start.h"

// The module's own path into `module` (empty when it cannot be read), and
// read_installed_host's result over `target`, `is_fixed` and `request`.
extern "C" __declspec(dllexport) int __cdecl garim_probe_read(
    const garim::ProductTarget *target, bool (*is_fixed)(const wchar_t *),
    garim::StartRequest *request, wchar_t *module, DWORD chars) {
  if (!garim::own_module_path(module, chars) && chars > 0) {
    module[0] = L'\0';
  }
  return garim::read_installed_host(*target, is_fixed, *request) ? 1 : 0;
}
