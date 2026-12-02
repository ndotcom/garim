// SPDX-License-Identifier: GPL-3.0-or-later
//
// What start_child reports to host_start_test about the process it became,
// through a section the test creates. The names carry the test's process
// id, which the child reads from its own directory's name
// (`garim-start-<pid>`), so nothing but the argument reaches its command
// line.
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
  uint32_t reserved;
  wchar_t command_line[1024];
  wchar_t directory[1024];
};

// The three object names for test process `pid`.
inline void report_names(unsigned long pid, wchar_t (&section)[64],
                         wchar_t (&report)[64], wchar_t (&done)[64]) {
  swprintf_s(section, L"Local\\GarimStartTest.%lu", pid);
  swprintf_s(report, L"Local\\GarimStartTest.%lu.report", pid);
  swprintf_s(done, L"Local\\GarimStartTest.%lu.done", pid);
}

} // namespace garim::test
