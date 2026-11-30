// SPDX-License-Identifier: GPL-3.0-or-later
//
// The DLL's lifetime: a count of every live COM object it made plus every
// IClassFactory::LockServer lock. DllCanUnloadNow answers S_OK only at zero,
// so COM never unloads the DLL while a factory, filter, pin reference or
// enumerator is alive (OBS issue 10566 is the failure this prevents: OBS
// counts only the factory and the filter).
#pragma once

#include <windows.h>

namespace garim {

void module_lock() noexcept;
void module_unlock() noexcept;

// The DLL's own handle; null when the code is linked into a test program.
HINSTANCE module_instance() noexcept;

// Holds one count for as long as the object it is a member of lives. Every
// COM class of the DLL has one; a class's destructor finishes its own work
// (joining the streaming thread) before this member is destroyed.
class ModuleRef {
public:
  ModuleRef() noexcept { module_lock(); }
  ModuleRef(const ModuleRef &) = delete;
  ModuleRef &operator=(const ModuleRef &) = delete;
  ~ModuleRef() { module_unlock(); }
};

} // namespace garim
