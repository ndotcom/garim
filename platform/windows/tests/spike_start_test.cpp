// SPDX-License-Identifier: GPL-3.0-or-later
//
// Built only in -start trees, where the filter's code (and so start_stubs)
// is also linked into the test executables, and garim-spike-stub.exe lies
// beside them: a test process must never start a stub.

#include "check.h"
#include "com_util.h"
#include "spike_start.h"

#include <tlhelp32.h>

#include <cwchar>

using namespace garim;

namespace {

// Stubs whose parent is this process. CreateProcessW returns only after the
// child exists, so a start made before the call is in the snapshot.
int own_stubs() {
  UniqueHandle snapshot(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0));
  if (snapshot.get() == INVALID_HANDLE_VALUE) {
    snapshot.release();
    return -1;
  }
  PROCESSENTRY32W entry{};
  entry.dwSize = sizeof(entry);
  int count = 0;
  for (BOOL more = Process32FirstW(snapshot.get(), &entry); more;
       more = Process32NextW(snapshot.get(), &entry)) {
    if (_wcsicmp(entry.szExeFile, L"garim-spike-stub.exe") == 0 &&
        entry.th32ParentProcessID == GetCurrentProcessId()) {
      ++count;
    }
  }
  return count;
}

void an_executable_starts_no_stub() {
  UniqueHandle stop(CreateEventW(nullptr, TRUE, FALSE, nullptr));
  CHECK(stop);
  spike::start_stubs(GetModuleHandleW(nullptr), stop.get());
  CHECK(own_stubs() == 0);
}

} // namespace

int main() {
  RUN(an_executable_starts_no_stub);
  return TEST_EXIT_CODE();
}
