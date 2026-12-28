// SPDX-License-Identifier: GPL-3.0-or-later
//
// What start_child reports to host_start_test about the process it became,
// through a section the test creates. The names carry the test's process
// id, which the child reads from its own directory's name
// (`garim-start-<pid>`), so nothing but the argument reaches its command
// line, and the test's creation time, which the child reads from the test
// process, so a later process that reuses the pid has other names.
#pragma once

#include <windows.h>

#include <cstdint>
#include <cwchar>

namespace garim::test {

inline constexpr DWORD kChildExitCode = 0x47524D31; // "GRM1"

struct StartReport {
  uint32_t start_number;      // the test's, before each start
  uint32_t reported_number;   // the child's copy of it
  uint32_t pid;               // the child's
  uint32_t error_mode;        // GetErrorMode
  uint32_t priority_class;    // GetPriorityClass
  uint32_t in_job;            // IsProcessInJob(any job)
  uint32_t has_test_variable; // GARIM_START_TEST is set
  uint32_t has_system_root;   // SystemRoot is set
  uint64_t inherited_handle;  // the test's inheritable event, by value
  uint32_t set_inherited;     // SetEvent on that value succeeded
  uint32_t parent_pid;        // the process that created the child
  uint64_t std_handles[3];    // GetStdHandle: input, output, error
  uint32_t std_valid;         // bit i: std_handles[i] is a handle here
  uint32_t report_handle;     // the child's own report event, by value
  wchar_t command_line[1024];
  wchar_t directory[1024];
};

// Each object name's buffer, in wide characters; the longest name, with a
// 10-digit pid and a 20-digit creation time, is 59.
inline constexpr std::size_t kNameLength = 96;

// The three object names for test process `pid`, created at `creation`.
inline void report_names(unsigned long pid, unsigned long long creation,
                         wchar_t (&section)[kNameLength],
                         wchar_t (&report)[kNameLength],
                         wchar_t (&done)[kNameLength]) {
  swprintf_s(section, L"Local\\GarimStartTest.%lu.%llu", pid, creation);
  swprintf_s(report, L"Local\\GarimStartTest.%lu.%llu.report", pid, creation);
  swprintf_s(done, L"Local\\GarimStartTest.%lu.%llu.done", pid, creation);
}

// `process`'s creation time (GetProcessTimes, 100 ns units since 1601);
// false when it cannot be read.
inline bool creation_time(HANDLE process, unsigned long long &out) {
  FILETIME created{};
  FILETIME ended{};
  FILETIME kernel{};
  FILETIME user{};
  if (!GetProcessTimes(process, &created, &ended, &kernel, &user)) {
    return false;
  }
  ULARGE_INTEGER value{};
  value.LowPart = created.dwLowDateTime;
  value.HighPart = created.dwHighDateTime;
  out = static_cast<unsigned long long>(value.QuadPart);
  return true;
}

} // namespace garim::test
