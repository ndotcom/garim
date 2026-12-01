// SPDX-License-Identifier: GPL-3.0-or-later
//
// Spike part 2 only, compiled into the filter when GARIM_SPIKE_START is on
// (branch spike/vcam-win-part2, never merged): measures what a process
// started from inside a camera reader becomes (ADR-0012's start of the
// host). The stub reports through its exit code (spike_result.h) and the
// probe's --watch mode reads it.
#pragma once

#include <windows.h>

namespace garim::spike {

// Starts garim-spike-stub.exe from this DLL's directory up to four times,
// variants a, b, c and, if c failed, r (README, "Spike part 2"). Holds no
// lock and never fails the caller: every error is logged with debug_log and
// dropped. Returns early between starts once `stop_event` is signalled.
// Does nothing when `dll` is the executable's own module (the filter's code
// linked into a test).
void start_stubs(HMODULE dll, HANDLE stop_event) noexcept;

} // namespace garim::spike
