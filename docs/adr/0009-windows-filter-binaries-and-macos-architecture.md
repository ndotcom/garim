---
status: "accepted"
date: 2026-11-29
decision-makers: [project owner]
consulted: [roadmap §1 and §7, windows-dshow.md, ADR-0002, research_notes virtual_camera_capture.md]
informed: [contributors]
---

# Windows filter for x86, x64 and Arm64X; Apple Silicon only on macOS

## Context and Problem Statement

ADR-0002 and `windows-dshow.md` say the DirectShow filter ships as x86 and
x64 DLLs. The Windows machine available for development is Windows 11 on
ARM, where native ARM64 apps load neither. OBS builds a separate ARM64 DLL
under the same GUID and documents that enabling it "will disable virtual
camera in emulated x64 apps". Separately, the build matrix assumes Intel
Macs, which nobody here can test.

## Decision Drivers

- One registration serves native ARM64 apps and emulated x64 apps.
- Every binary shipped was tested on a machine of its kind, or in CI.
- No driver code is written on an unchecked claim.

## Considered Options

Windows: (1) x86 and x64 only; (2) plus a plain ARM64 DLL under the same
CLSID, as OBS; (3) plus a plain ARM64 DLL under a second CLSID; (4) plus
Arm64X.
macOS: (a) Apple Silicon only; (b) universal, Intel on `tract` alone.

## Decision Outcome

Chosen: "x86, x64 and Arm64X" and "Apple Silicon only".

- The installer registers the x86 DLL on every system (32-bit apps read a
  redirected registry view), the x64 DLL on Intel and AMD systems, and the
  Arm64X DLL on Windows 11 on ARM. Windows 10 on ARM and 32-bit Windows
  are not supported.
- The host app is built native for each system: x64 and ARM64 on Windows
  and Linux. Task 0.4 sets the release matrix to match.
- Track B2's spike settles the following before the filter is written,
  and each has a stated outcome:
  1. Merged Arm64X (ARM64 and ARM64EC code in one DLL) or a code-free
     forwarder to two DLLs: both are built and loaded from an ARM64 and an
     x64 process on Windows on ARM. If both work, merged is used (fewer
     files to install and sign). If the DirectShow base classes do not
     compile as ARM64EC, the forwarder is used. If neither loads in both
     processes, B2 stops and a new ADR chooses between options 2 and 3.
  2. What a guest lists with an ARM64 DLL and an x64 DLL registered under
     two CLSIDs. If every app lists only the camera it can load, option 3
     replaces Arm64X by a new ADR, because it needs no ARM64EC build.
  3. Whether native ARM64 Zoom and Teams list DirectShow sources. If they
     do not, native ARM64 meeting apps on Windows are recorded as
     unsupported for the first release and the Media Foundation backend
     (4D) is planned for them; the phase 3 row is changed to say so.
- macOS release builds target `aarch64-apple-darwin` only.
- Accepting this ADR amends `windows-dshow.md`, the `platform/windows/`
  line in `CLAUDE.md`, ADR-0002 ("x86 and x64"), roadmap §1 and the first
  row of §7 (that Arm64X does not load on Intel and AMD becomes "expected,
  not documented"; the x64 runner records what happens, for information),
  task 0.1 (the ARM64EC build tools) and phase 3, and `release.yml` in
  task 0.4.

### Consequences

- Good, because the clash OBS documents does not arise.
- Bad, because no virtual camera was found that ships Arm64X; B2's spike
  carries real risk.
- Bad, because Intel Mac users get nothing, although report §9.11 names
  older Intel Macs among the machines to serve.
- License consequence: none.

### Confirmation

CI builds every DLL; a test graph pulls frames from the x64 DLL (x64
runner), from the Arm64X DLL in an ARM64 process and in an x64 process
(Windows 11 ARM runner), and from the x86 DLL (a 32-bit graph); the phase
3 table names the binary behind each check.

## Pros and Cons of the Options

- **x86 and x64 only**: softcam ships exactly this. Bad: nothing loads in
  native ARM64 apps, on the only Windows machine this project can test on.
- **ARM64 DLL, same CLSID**: OBS builds it today from one
  `VIRTUALCAM_GUID`. Bad: native ARM64 and emulated x64 processes share
  one registry view ("For x64 apps, there's no WOW64 layer and no separate
  registry"), so one `InprocServer32` path serves only one of them.
- **ARM64 DLL, second CLSID**: needs no ARM64EC build. Bad (inference from
  the shared registry view): every 64-bit app would list two cameras, one
  of which cannot load in it. A forum report that OBS's two builds
  "register different virtual cameras" is recorded in the research notes
  and does not match OBS's build file; B2's spike looks at what a guest
  with both registered actually lists.
- **Arm64X**: Microsoft names both cases: "A 64-bit COM server that both
  x64 and Arm64 apps call" and "A plugin that loads into either an x64 or
  Arm64 app". Bad: x64 emulation exists only on Windows 11 on ARM, and the
  toolchain needs Visual Studio 2022 17.4 or later with the ARM64 tools.
- **Universal macOS build**: needs no ONNX Runtime on Intel, only `tract`.
  Bad: approving a camera extension cannot be done on a CI runner and
  there is no Intel Mac here, so the extension would ship untested. The
  x64 Windows DLL differs: its registration and frames are tested in CI.

## More Information

- Arm64X: <https://learn.microsoft.com/en-us/windows/arm/arm64x-pe>,
  <https://learn.microsoft.com/en-us/windows/arm/arm64x-build>,
  <https://learn.microsoft.com/en-us/windows/arm/arm64ec-build>.
- Registry views: <https://learn.microsoft.com/en-us/windows/arm/apps-on-arm-x86-emulation>,
  <https://learn.microsoft.com/en-us/windows/win32/winprog64/shared-registry-keys>.
- OBS: <https://obsproject.com/kb/windows-on-arm>,
  <https://github.com/obsproject/obs-studio/blob/master/plugins/win-dshow/virtualcam-module/CMakeLists.txt>.
- Other Arm64X users: MediaInfo 24.12 ("ARM64X DLL is available
  separately"); NanaZip's maintainer prefers an out-of-process shell
  extension to avoid it (<https://github.com/M2Team/NanaZip/pull/617>),
  which an in-process DirectShow filter cannot do.
- Arm64-only macOS: `research_notes`, rust_stack_update_distribution.md.
- Not found: Microsoft guidance on COM entry points in a forwarder; any
  statement on Arm64X on Intel or AMD; which architecture Teams' media
  process runs as.
- Relates to ADR-0002, ADR-0007. Amends ADR-0002.
- **Amendment, 2026-12-15: on which permission the three adapted functions are distributed.** The filter holds three functions adapted from libdshowcapture's `source/output-filter.cpp` (LGPL-2.1-or-later; `THIRD_PARTY.md`). A licence audit of that day found that no LGPL text was shipped with the filter, that the adapted files carried no dated notice of the change, and that nothing said on which of the licence's permissions the code is conveyed inside a GPL-3.0-or-later binary. Options put to the maintainer: (A) leave the files as they are and add a sentence; (B) move the three functions into files of their own labelled LGPL-2.1-or-later; (C) label the two files `GPL-3.0-or-later AND LGPL-2.1-or-later`; (D) convey them under LGPL-2.1 section 3, which requires altering the notices to refer to the GPL version 2 (or a newer version the conveyor names); (E) take them under version 3 of the LGPL, which "any later version" allows, and convey them in the GPL-3.0-or-later filter without version 3's additional permissions (GPL-3.0 section 7), leaving every upstream notice as it is; (F) ask upstream. The recommendation was (E) with (C)'s label; the maintainer answered "권고대로" (2026-12-15). Both texts travel with the filter (`licenses\LGPL-2.1-or-later.txt`, `licenses\LGPL-3.0-or-later.txt`), both source files say the sentence above the dated line of the adaptation, and the installer's script tests hold the texts' hashes, the stage entries and the headers. No notice of upstream's is altered. Setup files built before this change lack the texts and are not to be given to anyone. On 2026-12-15 (KST), on the maintainer's word ("지워"), the workflow artifacts that held them were deleted: 618 of CI's (`garim-setup-*-unsigned-ci`, every unexpired one built before #773 merged from a commit without the text) and the 22 of the release workflow (`archive-windows-x64`, `archive-windows-arm64`, eleven runs of 2026-12-08 to 2026-12-10, three of them tag pushes v0.0.1 to v0.0.3; their Setup programs' SHA-256 are in the run logs). Artifacts of open branches that had not yet taken main in are left to expire (seven days).
