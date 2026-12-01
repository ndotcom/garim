// SPDX-License-Identifier: GPL-3.0-or-later
//
// garim-spike-stub.exe "<path>" garim-spike <variant> <reader pid> <previous
// error> <start time>: spike part 2's stand-in for the host that the filter
// will start (ADR-0012). It measures what it became (job, job limits,
// integrity, AppContainer, Administrators), lives ten seconds so a reader
// that goes away meanwhile can be seen to take it along or not, and returns
// the facts as its exit code (spike_result.h). The command line's numbers
// are for the watcher, which reads them from outside; the stub only checks
// the marker. A Windows-subsystem program, as the host will be: it opens no
// file, pipe, socket or named object and creates no window.

#include "spike_result.h"

#include <cstdlib>
#include <cwchar>

int WINAPI wWinMain(HINSTANCE, HINSTANCE, PWSTR, int) {
  if (__argc < 2 || std::wcscmp(__wargv[1], L"garim-spike") != 0) {
    return 2;
  }
  const garim::spike::Facts facts = garim::spike::measure_self();
  Sleep(10'000);
  return static_cast<int>(garim::spike::encode(facts));
}
