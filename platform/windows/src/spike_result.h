// SPDX-License-Identifier: GPL-3.0-or-later
//
// Spike part 2 only (branch spike/vcam-win-part2, never merged): what a
// process started from inside a camera reader can learn about itself, and
// how it reports that through its exit code alone (no file, pipe or named
// object). Used by the stub, by the probe's modes and by the filter's
// `-start` build.
//
// The exit code keeps results apart from ordinary codes in Chromium's manner
// (chromium/src@0fd67798, sandbox/win/tests/common/controller.h L50-97: test
// results under the customer bit and a facility of their own, read by the
// parent from the child's exit code, controller.cc L273-280).
#pragma once

#include <windows.h>

#include <cstddef>
#include <cstdint>

namespace garim::spike {

enum class Integrity : uint32_t {
  Unknown,
  Untrusted,
  Low,
  Medium,
  High,
  System
};

struct Facts {
  bool in_job = false;            // IsProcessInJob(self, nullptr)
  bool limits_read = false;       // QueryInformationJobObject(nullptr) worked
  bool kill_on_job_close = false; // limits of the immediate job
  bool breakaway_ok = false;
  bool silent_breakaway_ok = false;
  Integrity integrity = Integrity::Unknown; // TokenIntegrityLevel, by RID
  bool app_container = false;               // TokenIsAppContainer
  bool admin_enabled = false; // CheckTokenMembership(Administrators)
  bool admin_check_failed = false;
};

// Customer bit 29 and the tag 0x6A7 in bits 16-27; bits 12-15 are zero.
// Bits 0-4 the job facts, 5-7 the integrity, 8 app container, 9 admin
// enabled, 10 always set (so a result is never the bare tag), 11 admin check
// failed.
inline constexpr uint32_t kResultTag = 0x26A70000;

uint32_t encode(const Facts &facts) noexcept;
// True, and `facts` filled, only for a code that encode can produce: bits
// 12-31 equal the tag, bit 10 is set and the integrity is at most System.
bool decode(uint32_t exit_code, Facts &facts) noexcept;
// Microsoft's ranges of SECURITY_MANDATORY_*_RID: a RID between two named
// levels (medium plus, 0x2100) counts as the lower one.
Integrity integrity_from_rid(DWORD rid) noexcept;
// Measures the calling process. A query that fails leaves its fact false
// (or Unknown, or admin_check_failed set).
Facts measure_self() noexcept;

// Firefox's rule for asking to break away from the job one is in
// (mozilla-firefox/firefox@229b0fef, toolkit/xre/nsWindowsRestart.cpp
// L66-109, NeedToBreakAwayFromJob): only from a job that kills its processes
// when closed and allows breakaway, since "CreateProcess fails if we try to
// break away from a job but it's not allowed".
bool breakaway_needed(bool in_job, DWORD limit_flags) noexcept;

// Writes `"<stub>" garim-spike <variant> <reader pid> <previous error>
// <start time>` (argv[0] included, as CreateProcessW's documentation asks
// when lpApplicationName is given). False, with `out` unspecified, when it
// does not fit in `capacity` characters including the terminator.
bool command_line(wchar_t *out, size_t capacity, const wchar_t *stub_path,
                  wchar_t variant, DWORD reader_pid, DWORD previous_error,
                  uint64_t start_time) noexcept;

// The fields command_line writes after the program path.
struct StubLine {
  wchar_t variant = 0;
  DWORD reader_pid = 0;
  DWORD previous_error = 0;
  uint64_t start_time = 0;
};
// Reads back what command_line wrote: a quoted program path, then exactly
// `garim-spike <a|b|c|r> <pid> <error> <time>` (trailing spaces allowed).
bool parse_stub_line(const wchar_t *line, StubLine &out) noexcept;

// Another process's command line, read from outside with only
// PROCESS_QUERY_LIMITED_INFORMATION. 0 with `out` filled; otherwise the
// NTSTATUS of the query, or a negative value when the result is malformed
// or does not fit in `capacity` characters with its terminator.
long read_command_line(HANDLE process, wchar_t *out, size_t capacity) noexcept;

} // namespace garim::spike
