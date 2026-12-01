// SPDX-License-Identifier: GPL-3.0-or-later
//
// Three ways of starting a helper from inside the reader's process, after
// the precedents that do it:
//   a  akvirtualcamera starts its service from inside the reader with
//      CREATE_DEFAULT_ERROR_MODE, no handle inheritance and no breakaway
//      (webcamoid/akvirtualcamera@9cf77ae6, windows/PlatformUtils/src/
//      utils.cpp L1615-1689). Its CREATE_NO_WINDOW and DETACHED_PROCESS are
//      left out: the stub is a Windows-subsystem program, and Microsoft's
//      process-creation-flags page says the first "is ignored if the
//      application is not a console application" and gives the second "for
//      console processes".
//   b  as a, plus CREATE_BREAKAWAY_FROM_JOB only when breakaway_needed says
//      so (mozilla-firefox/firefox@229b0fef, toolkit/xre/nsWindowsRestart.cpp
//      L66-109, L139-140).
//   c  as a, plus CREATE_BREAKAWAY_FROM_JOB always (chromium/src@0fd67798,
//      base/process/launch_win.cc L384-386; mozilla-firefox/firefox@229b0fef,
//      toolkit/crashreporter/nsExceptionHandler.cpp L1174-1184). If it
//      fails, r starts as a with c's error on its command line: a plain
//      start after a refused breakaway (this spike's own; no precedent
//      retries).
// The stub's working directory is its own directory, so no handle to the
// reader's current directory is kept (chromium/src@0fd67798,
// chrome/browser/first_run/upgrade_util_win.cc L428-434).

#include "spike_start.h"

#include "com_util.h"
#include "spike_result.h"

#include <cwchar>

namespace garim::spike {

namespace {

constexpr wchar_t kStubName[] = L"garim-spike-stub.exe";
constexpr size_t kPathCapacity = 1024;

// The stub's full path and its directory; false if the DLL's path cannot be
// read or the result does not fit.
bool stub_paths(HMODULE dll, wchar_t (&stub)[kPathCapacity],
                wchar_t (&directory)[kPathCapacity]) noexcept {
  const DWORD length = GetModuleFileNameW(dll, directory, kPathCapacity);
  if (length == 0 || length >= kPathCapacity) {
    return false;
  }
  wchar_t *slash = wcsrchr(directory, L'\\');
  if (slash == nullptr) {
    return false;
  }
  *slash = L'\0';
  return _snwprintf_s(stub, kPathCapacity, _TRUNCATE, L"%ls\\%ls", directory,
                      kStubName) >= 0;
}

uint64_t precise_now() noexcept {
  FILETIME now;
  GetSystemTimePreciseAsFileTime(&now);
  return (static_cast<uint64_t>(now.dwHighDateTime) << 32) | now.dwLowDateTime;
}

bool job_wants_breakaway() noexcept {
  BOOL in_job = FALSE;
  JOBOBJECT_EXTENDED_LIMIT_INFORMATION limits{};
  if (!IsProcessInJob(GetCurrentProcess(), nullptr, &in_job) ||
      !QueryInformationJobObject(nullptr, JobObjectExtendedLimitInformation,
                                 &limits, sizeof(limits), nullptr)) {
    return false; // a failed query counts as not allowed
  }
  return breakaway_needed(in_job != FALSE,
                          limits.BasicLimitInformation.LimitFlags);
}

// One start; 0 when it worked, else GetLastError() of the failure.
DWORD start_one(const wchar_t *stub, const wchar_t *directory, wchar_t variant,
                DWORD flags, DWORD previous_error) noexcept {
  wchar_t line[kPathCapacity + 96];
  if (!command_line(line, _countof(line), stub, variant, GetCurrentProcessId(),
                    previous_error, precise_now())) {
    return ERROR_INSUFFICIENT_BUFFER;
  }
  STARTUPINFOW startup{};
  startup.cb = sizeof(startup);
  PROCESS_INFORMATION process{};
  if (!CreateProcessW(stub, line, nullptr, nullptr, FALSE, flags, nullptr,
                      directory, &startup, &process)) {
    return GetLastError();
  }
  CloseHandle(process.hThread);
  CloseHandle(process.hProcess);
  return 0;
}

bool stop_requested(HANDLE stop_event) noexcept {
  return WaitForSingleObject(stop_event, 0) == WAIT_OBJECT_0;
}

// One start, logged; updates `previous_error` when it fails. False when
// stop was requested before it.
bool start_logged(HANDLE stop_event, const wchar_t *stub,
                  const wchar_t *directory, wchar_t variant, DWORD flags,
                  DWORD &previous_error, DWORD &error) noexcept {
  if (stop_requested(stop_event)) {
    return false;
  }
  error = start_one(stub, directory, variant, flags, previous_error);
  debug_log(L"spike: start %lc flags 0x%08lx: error %lu",
            static_cast<wint_t>(variant), static_cast<unsigned long>(flags),
            static_cast<unsigned long>(error));
  if (error != 0) {
    previous_error = error;
  }
  return true;
}

} // namespace

void start_stubs(HMODULE dll, HANDLE stop_event) noexcept {
  // The filter's code is also linked into the test executables of -start
  // trees, beside the stub: only the DLL may start stubs.
  if (dll == nullptr || dll == GetModuleHandleW(nullptr)) {
    debug_log(L"spike: not in a DLL, no start");
    return;
  }
  wchar_t stub[kPathCapacity];
  wchar_t directory[kPathCapacity];
  if (!stub_paths(dll, stub, directory)) {
    debug_log(L"spike: no stub path");
    return;
  }
  const DWORD plain = CREATE_DEFAULT_ERROR_MODE;
  const DWORD asked =
      plain | (job_wants_breakaway() ? CREATE_BREAKAWAY_FROM_JOB : 0);
  DWORD previous_error = 0; // of the latest failed start in this call
  DWORD error = 0;
  if (!start_logged(stop_event, stub, directory, L'a', plain, previous_error,
                    error) ||
      !start_logged(stop_event, stub, directory, L'b', asked, previous_error,
                    error) ||
      !start_logged(stop_event, stub, directory, L'c',
                    plain | CREATE_BREAKAWAY_FROM_JOB, previous_error, error) ||
      error == 0) {
    return;
  }
  // c failed: r shows whether a plain start still works; c's error is on
  // its command line.
  start_logged(stop_event, stub, directory, L'r', plain, previous_error, error);
}

} // namespace garim::spike
