// SPDX-License-Identifier: GPL-3.0-or-later
//
// `start_job_helper <path>`: calls the filter's start() for the host at
// <path> (host_start_test's copy of start_child), from inside whatever job
// host_start_test put this process in, so the test's own process joins no
// job. Exit status: 0 when a process was created, otherwise 100 plus the
// failed step; the step and its Win32 error are printed.

#include "garim_transport.h"
#include "host_start.h"

#include <cstdio>
#include <memory>

int wmain(int argc, wchar_t **argv) {
  if (argc != 2) {
    std::printf("usage: start_job_helper <path>\n");
    return 64;
  }
  std::unique_ptr<garim::StartRequest> request(new garim::StartRequest);
  wcsncpy_s(request->path, argv[1], _TRUNCATE);
  if (!garim::build_command_line(*request, GARIM_HOST_FILE_NAME,
                                 garim::drive_is_fixed)) {
    std::printf("start_job_helper: path refused\n");
    return 65;
  }
  const garim::StartResult result = garim::start(*request);
  std::printf("start_job_helper: step %d, error %lu\n",
              static_cast<int>(result.step), result.error);
  return result.step == garim::StartStep::None
             ? 0
             : 100 + static_cast<int>(result.step);
}
