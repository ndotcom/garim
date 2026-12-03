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
- Frames cross from the Rust host to the filter as ADR-0021 decides: a
  section of three frame slots that the host creates and the filter maps
  read-only and polls on its own timer (no frame event); the filter
  reports that it is streaming by a heartbeat in the host's table of
  readers and sets the wake event, so the pipeline can wake and sleep.
  The filter creates none of the named objects, holds the section only
  while it streams, and never writes it. Keep the layout in one header
  generated from `garim-vcam` with `cbindgen`, checked in, versioned in
  the objects' names, and changed only with an ADR.
- Design references: OBS `win-dshow` virtualcam module (GPL-2.0-or-later),
  `tshino/softcam` and `schellingb/UnityCapture` (MIT). Keep copyright
  headers on copied code; list in `THIRD_PARTY.md`.
- Host absence: when no fresh frame arrives within the timeout, the filter
  outputs a placeholder frame, never the last real frame indefinitely.
  (The filter's rule is unchanged by ADR-0004's amendment of 2026-12-03:
  a late host may send its last frame again within its own bound.) The
  placeholder is the neutral frame while a start of the host is under way, or a resting
  host's beat proves one, and its start-up allowance has not ended; ADR-0021's Freshness rule says
  which starts a streaming run counts and from when, and that a reader the
  host has lapped is shown the neutral frame. Otherwise the placeholder is
  the "Garim is not running" picture (ADR-0012).
- C++17, `/W4 /WX`, no exceptions across the COM boundary, RAII for all
  handles. `clang-format` with the repo `.clang-format`.
- Build with CMake + MSVC on Windows only; a Media Foundation virtual camera
  (Windows 11) is a planned second backend, not a replacement.
