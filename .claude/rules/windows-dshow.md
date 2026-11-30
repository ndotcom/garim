---
paths:
  - "platform/windows/**"
  - "**/*.cpp"
  - "**/*.hpp"
  - "**/*.h"
---

# Windows: DirectShow source filter (C++)

- Deliver x86, x64 and Arm64X DLLs (ADR-0009): x86 for 32-bit consumers on
  every system, x64 on Intel and AMD, Arm64X on Windows 11 on ARM, where
  one registration serves native ARM64 and emulated x64 consumers. In the product, registration (`regsvr32`, HKLM COM keys) is done
  by the installer with admin rights. During development the agent may
  register and unregister the filter on the development machine or guest to
  test it, and unregisters what it registered when the test ends.
- Frames cross from the Rust host to the filter through a shared-memory ring
  with a header (format, stride, frame counter, timestamp) plus a named
  event; the filter's `Run/Pause/Stop` state is reported back to the host via
  a named event so the pipeline can wake and sleep. Keep the IPC struct
  layout in one header shared with `garim-vcam` (via `bindgen`/`cbindgen`),
  versioned, and changed only with an ADR.
- Design references: OBS `win-dshow` virtualcam module (GPL-2.0-or-later),
  `tshino/softcam` and `schellingb/UnityCapture` (MIT). Keep copyright
  headers on copied code; list in `THIRD_PARTY.md`.
- Host absence: when no fresh frame arrives within the timeout, the filter
  outputs a placeholder frame, never the last real frame indefinitely. The
  placeholder is the neutral frame while a start of the host is under way
  and its start-up allowance has not ended, and the "Garim is not running"
  picture otherwise (ADR-0012).
- C++17, `/W4 /WX`, no exceptions across the COM boundary, RAII for all
  handles. `clang-format` with the repo `.clang-format`.
- Build with CMake + MSVC on Windows only; a Media Foundation virtual camera
  (Windows 11) is a planned second backend, not a replacement.
