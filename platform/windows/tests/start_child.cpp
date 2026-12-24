// SPDX-License-Identifier: GPL-3.0-or-later
//
// The child host_start_test starts under the host's file name: it reports
// its command line, directory, environment, error mode, priority class, job,
// parent, standard handles and whether the test's inheritable handle is
// usable in it, then waits for
// the test's "done" event or the test's exit and leaves with a fixed code,
// so a test that dies leaves no child behind.
//
// It imports kernel32 alone (the static CRT included): no user32 or gdi32,
// since a child given winsta0\Default by a runner in session 0 must not
// need the window station to initialise.

#include "start_report.h"

#include <tlhelp32.h>

#include <cstdlib>
#include <cwchar>

using garim::test::StartReport;

namespace {

// The test's process id, from this image's directory, `garim-start-<pid>`.
unsigned long test_pid() {
  wchar_t path[MAX_PATH];
  const DWORD length = GetModuleFileNameW(nullptr, path, MAX_PATH);
  if (length == 0 || length >= MAX_PATH) {
    return 0;
  }
  wchar_t *file = wcsrchr(path, L'\\');
  if (file == nullptr) {
    return 0;
  }
  *file = L'\0';
  const wchar_t *directory = wcsrchr(path, L'\\');
  const wchar_t *prefix = L"garim-start-";
  if (directory == nullptr ||
      wcsncmp(directory + 1, prefix, wcslen(prefix)) != 0) {
    return 0;
  }
  return wcstoul(directory + 1 + wcslen(prefix), nullptr, 10);
}

bool has_variable(const wchar_t *name) {
  wchar_t value[8];
  return GetEnvironmentVariableW(name, value, 8) != 0 ||
         GetLastError() != ERROR_ENVVAR_NOT_FOUND;
}

DWORD parent_pid() {
  HANDLE snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
  if (snapshot == INVALID_HANDLE_VALUE) {
    return 0;
  }
  PROCESSENTRY32W entry{};
  entry.dwSize = sizeof(entry);
  DWORD parent = 0;
  for (BOOL more = Process32FirstW(snapshot, &entry); more;
       more = Process32NextW(snapshot, &entry)) {
    if (entry.th32ProcessID == GetCurrentProcessId()) {
      parent = entry.th32ParentProcessID;
      break;
    }
  }
  CloseHandle(snapshot);
  return parent;
}

// Each standard handle's value, and whether that value is a handle in this
// process (a value copied from the parent without inheritance is not; one
// that collides with a handle of this process's own fails the test falsely,
// never passes it falsely).
void fill_standard_handles(StartReport &r) {
  const DWORD which[3] = {STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
                          STD_ERROR_HANDLE};
  r.std_valid = 0;
  for (int i = 0; i < 3; ++i) {
    HANDLE handle = GetStdHandle(which[i]);
    r.std_handles[i] =
        static_cast<uint64_t>(reinterpret_cast<uintptr_t>(handle));
    DWORD flags = 0;
    if (handle != nullptr && handle != INVALID_HANDLE_VALUE &&
        GetHandleInformation(handle, &flags)) {
      r.std_valid |= 1u << i;
    }
  }
}

// The test's inheritable event, by the value the test wrote: settable here
// only if it was inherited. Handle values are per process, so the value can
// name one of this process's own handles; it is called before this process
// opens the report event, so such a value cannot ring that event and wake
// the test before the record is written. It can still meet an event made in
// this process before wmain and then read true falsely, which is why the
// test rests its verdict on its own event's state, not on this result.
bool inheritable_was_inherited(const StartReport &r) {
  const auto value = static_cast<uintptr_t>(r.inherited_handle);
  return SetEvent(reinterpret_cast<HANDLE>(value)) != 0;
}

void fill(StartReport &r, bool set_inherited, HANDLE report) {
  r.pid = GetCurrentProcessId();
  r.parent_pid = parent_pid();
  fill_standard_handles(r);
  r.error_mode = GetErrorMode();
  r.priority_class = GetPriorityClass(GetCurrentProcess());
  BOOL in_job = FALSE;
  IsProcessInJob(GetCurrentProcess(), nullptr, &in_job);
  r.in_job = in_job ? 1 : 0;
  r.has_test_variable = has_variable(L"GARIM_START_TEST") ? 1 : 0;
  r.has_system_root = has_variable(L"SystemRoot") ? 1 : 0;
  r.set_inherited = set_inherited ? 1 : 0;
  // A handle value fits in 32 bits, in 64-bit processes too.
  r.report_handle = static_cast<uint32_t>(reinterpret_cast<uintptr_t>(report));
  wcsncpy_s(r.command_line, GetCommandLineW(), _TRUNCATE);
  GetCurrentDirectoryW(static_cast<DWORD>(_countof(r.directory)), r.directory);
  r.reported_number = r.start_number;
}

} // namespace

int wmain() {
  const unsigned long pid = test_pid();
  HANDLE test =
      OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
  unsigned long long test_created = 0;
  unsigned long long created = 0;
  // A test created after this child is another process that reuses the
  // pid: the test that started this child is older than it.
  if (test == nullptr || !garim::test::creation_time(test, test_created) ||
      !garim::test::creation_time(GetCurrentProcess(), created) ||
      test_created > created) {
    return 2;
  }
  wchar_t section_name[garim::test::kNameLength];
  wchar_t report_name[garim::test::kNameLength];
  wchar_t done_name[garim::test::kNameLength];
  garim::test::report_names(pid, test_created, section_name, report_name,
                            done_name);
  HANDLE section = OpenFileMappingW(FILE_MAP_WRITE, FALSE, section_name);
  if (section == nullptr) {
    return 2;
  }
  auto *r = static_cast<StartReport *>(
      MapViewOfFile(section, FILE_MAP_WRITE, 0, 0, sizeof(StartReport)));
  if (r == nullptr) {
    return 3;
  }
  // Before the events are opened: see inheritable_was_inherited.
  const bool inherited = inheritable_was_inherited(*r);
  HANDLE report = OpenEventW(EVENT_MODIFY_STATE, FALSE, report_name);
  HANDLE done = OpenEventW(SYNCHRONIZE, FALSE, done_name);
  if (report == nullptr || done == nullptr) {
    return 2;
  }
  fill(*r, inherited, report);
  MemoryBarrier();
  SetEvent(report);
  const HANDLE waits[] = {done, test};
  WaitForMultipleObjects(2, waits, FALSE, INFINITE);
  return static_cast<int>(garim::test::kChildExitCode);
}
