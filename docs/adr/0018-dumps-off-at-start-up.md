---
status: "accepted"
date: 2026-12-01
decision-makers: [maintainer]
consulted: []
informed: []
---

# The host switches off core dumps and error-report memory at start-up, by system calls of its own

## Context and Problem Statement

A Garim process holds camera frames in memory. If it aborts, the system
may write that memory to disk: a core file, a dump piped to a collector,
or an error report. ADR-0008 says this must not happen and leaves the
how to "the phase 2 design, with precedent and a test";
`privacy-invariants.md` allows a dying process only because dumps are
off. Nothing in the code does it yet: only the spike scripts did, from
outside the process and for the whole machine. Doing it in-process
needs system calls, so a dependency or `unsafe` in `garim-app`, which
no accepted ADR names. This blocks `main` (phase 2, part 2).

## Decision Drivers

- Invariant 4: no frame reaches disk, including when the process dies.
- A shipped app cannot ask the user to change machine-wide settings.
- `unsafe` only where the rules name it; dependencies need an ADR.
- Developers must still be able to debug a build.

## Considered Options

1. **Own calls, per system, as the first action of `main` after the
   ONNX Runtime switches** (the calls below).
2. The `secmem-proc` crate (MIT OR Apache-2.0): Linux `prctl` and
   rlimit, macOS `PT_DENY_ATTACH` and rlimit, Windows a process DACL.
3. Nothing in-process: rely on the installer or the user's settings, as
   the spike scripts did.

## Decision Outcome

Chosen option: "1", because it is the smallest set of calls that the
precedents agree on, without the parts of option 2 Garim does not want
(it refuses to run under a debugger, and on Windows sets a DACL but no
error-reporting flag); option 3 cannot be shipped.

Calls, each with precedent read in source (2026-12-01):

- **Linux**: `prctl(PR_SET_DUMPABLE, 0)`, then `setrlimit(RLIMIT_CORE,
  0)`. The first stops every dump, piped ones included (kernel
  `fs/coredump.c`: a non-dumpable task is skipped before any pipe or
  file), so it covers systemd-coredump and apport; the limit alone does
  not (core(5): ignored for a piped pattern). OpenSSH
  (`platform-tracing.c`, `ssh-agent.c`), GnuPG (`common/sysutils.c`) and
  KeePassXC (`src/core/Bootstrap.cpp`) do one or both.
- **macOS**: `setrlimit(RLIMIT_CORE, 0)` (GnuPG, KeePassXC). Not
  `ptrace(PT_DENY_ATTACH)`: it stops debuggers, and nothing read shows
  it stops a crash report.
- **Windows**: `SetErrorMode(SEM_FAILCRITICALERRORS |
  SEM_NOGPFAULTERRORBOX)` ("the system does not invoke Windows Error
  Reporting"; LLVM `Windows/Process.inc`) and
  `WerSetFlags(WER_FAULT_REPORTING_FLAG_NOHEAP)` ("do not collect heap
  information"). Not `WerAddExcludedApplication`: it writes the registry
  and outlives the process (LLVM rejects it for that).
- A debug build skips the Linux `prctl`, which also blocks a debugger's
  attach; a release build always makes it. No setting switches it.
- A call that fails is logged with its status and the host continues:
  the frame path is unchanged, and the status line says dumps could not
  be switched off (wording with A4).

Where the code lives: a module `garim-app::harden`, called from `main`.
Through `libc` (already in the dependency tree) and `windows-sys`, each
call needs `unsafe`; `rust.md`'s list of exceptions gains this module by
name (approved by the maintainer with this ADR, 2026-12-01).

### Consequences

- Good, because the process no longer depends on machine settings to
  keep frames out of dumps.
- Bad, because some cases stay open (below).
- License consequence: `libc` and `windows-sys` are MIT OR Apache-2.0;
  `libc` is already in the tree; `license-auditor` confirms both and
  `deny.toml` is not expected to change.

Not covered, by any precedent read: memory paged to swap or written to
a hibernation file; a dump an administrator asks for (Task Manager,
ProcDump) or configures (`LocalDumps`, which "are configured and
controlled independently of the rest of the WER infrastructure"); kernel
crash dumps. Unverified, each a hands-on or guest check before this ADR
is confirmed:

- Windows: Rust's `abort` uses `__fastfail`; whether the two calls keep
  a `LocalDumps` dump or a WER report of a fast-fail from holding heap.
  [Measured on 2026-12-29 in the Windows 11 guest (26300, ARM64; x64
  helpers under emulation; 24 runs): with the two settings in force
  (`GetErrorMode` 3, `WerGetFlags` 1) an access violation, a fail-fast
  and an unhandled exception left NO report and NO dump, also with a
  machine-wide `LocalDumps` set to full dumps; without them a report
  and a mini dump held neither a marked mapped view nor a marked
  private buffer, and a FULL dump held both. A process that ends
  itself with `TerminateProcess` left nothing in any configuration.
  What was measured: a bare process; the machine-wide key; a crash, a
  fail-fast and an unhandled exception. NOT measured and not claimed: a
  report for a hung application; a crash handler inside the process (a
  camera vendor's Media Foundation component loaded into a capture
  process could write a dump of its own before Windows' reporting
  acts); a per-application `LocalDumps` key or a custom dump type; a
  dump a user or an administrator asks for; the pagefile and the
  hibernation file; the copies Windows' own camera service holds.
  Not split: which of the two settings does it. One guest; a kernel
  dump holds all memory whatever a process sets. So "not covered"
  above is too weak for `LocalDumps` on this build: recorded as
  measured, not as a guarantee.]
- macOS: a crash report (`.ips`) holds thread backtraces and registers
  and lists no heap contents (Apple, "Examining the fields in a crash
  report"); whether stack memory with pixel bytes can appear in one, and
  whether to remove the task's exception ports as LLVM does
  (`Unix/Process.inc`, "Disable crash reporting on Mac OS X"; untested
  on a current system).
- Linux: Debian's patched systemd-coredump and apport's report file,
  with `PR_SET_DUMPABLE` at 0.

### Confirmation

- Unit tests after `harden()`: `getrlimit(RLIMIT_CORE)` reads 0 (Linux,
  macOS); `prctl(PR_GET_DUMPABLE)` reads 0 (Linux); `GetErrorMode` holds
  both flags (Windows).
- A CI job on each system aborts a child process that holds a marker
  pattern in memory and asserts that no file on the machine holds the
  marker afterwards (core, dump, report), with a control run without
  `harden()` where the runner is configured to produce one.
- `privacy-reviewer` on the change; a run no longer needs machine-wide switches.

## More Information

Relates to ADR-0008 (the requirement), ADR-0007 (the other first action
of `main`). Precedents: OpenSSH `openbsd-compat/platform-tracing.c`,
`ssh-agent.c`; GnuPG `common/sysutils.c`; KeePassXC
`src/core/Bootstrap.cpp`; LLVM `lib/Support/Unix/Process.inc` and
`Windows/Process.inc`; Linux `fs/coredump.c`; core(5); Microsoft Learn
on `SetErrorMode`, `WerSetFlags` and "Collecting user-mode dumps".

## Amendment, 2026-12-08: two Windows steps that narrow the library search

`harden` gains two Windows steps (both `unsafe` exceptions of `rust.md`,
approved by the maintainer on 2026-12-08). They are not about dumps; they
live here because `harden` is the module for what the process does to
itself at start-up before anything else runs.

1. As its first Windows step, `SetDllDirectoryW` with an empty string:
   the current directory leaves the search order of every library the
   process loads by name. Nothing else is restricted. Precedent: Firefox's
   main process does exactly and only this
   (`toolkit/xre/nsWindowsWMain.cpp`), VLC (`bin/winvlc.c`) and OBS
   (`frontend/obs-main.cpp`) do it too, and Microsoft's "Dynamic-Link
   Library Security" recommends it.
2. `narrow_library_import_search`: one `LoadLibraryExW` of the ONNX Runtime
   library with `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR |
   LOAD_LIBRARY_SEARCH_SYSTEM32`, once per process, the handle kept; called
   only through `garim-vision`'s hook (ADR-0007's amendment of this day).
   Precedent: the Vulkan loader loads drivers with such search flags
   (`loader/vk_loader_platform.c`); Firefox's updater and 7-Zip pre-load
   named libraries by their full system path.

Considered and not taken for 0.1.0: the process-wide
`SetDefaultDllDirectories`, which rustup, PuTTY, 7-Zip, VLC and OBS call
first thing and Microsoft recommends. The projects disagree on the set
(system directory only; with user directories; the default set), Firefox
reverted Chromium's narrower set in its sandbox for regressions, the call
cannot be undone, and no primary source says how Windows' `opengl32.dll`
finds a vendor driver's neighbours in a restricted process, while the only
test machine loads no vendor driver. If it went wrong, every user would see
a window that cannot open; the narrow step, if it goes wrong, fails one
library load, which ends in the neutral frame. It is recorded as later
hardening (OBS's set first), for when a machine with a real graphics
driver can run the window.

[2026-12-24: closed as not taken, for a stronger reason than the one
above (the Windows lane's plan, read against the release build's own
import listing): `OPENGL32.dll` and nine other libraries that are not
"known DLLs" (msimg32, uiautomationcore, wtsapi32, crypt32, comctl32,
dwmapi, imm32, uxtheme, bcryptprimitives) are in the host's IMPORT TABLE.
Windows binds them before `main` runs, the application's directory first;
neither `SetDefaultDllDirectories` nor a preload from System32 (what Qt
and ANGLE do for a load by name) can change where they come from. Only
delay-loading each and loading it from System32 before first use would
(as the host does for three Media Foundation libraries), and whoever can
write the directory can replace the executable itself. The protection is
the installation directory's access list, which Setup checks. Microsoft's
own triage ("Triaging a DLL planting vulnerability", MSRC, 4 April 2018,
https://www.microsoft.com/en-us/msrc/blog/2018/04/triaging-a-dll-planting-vulnerability
, read by a worker of the Windows lane on 2026-12-24) treats a planted
library in a trusted application directory as a defence-in-depth issue
"that will be considered for updates in future versions only", and one in
an untrusted directory as "vNext consideration". Projects read at the
source disagree: Chromium restricts its sandboxed children process-wide;
Qt and ANGLE pin opengl32 to System32 for the load by name; SDL, GLFW,
Firefox's WGL and glutin load by name and accept the application's
directory; OBS's `SetDefaultDllDirectories` broke third-party DirectShow
filters registered by a bare name. Stated limit, for the release notes: a
copy of Garim run from a folder that others can write is as trustworthy
as that folder. The delay-load route, if wanted, is its own amendment
after 0.1.0. Entered by the coordinator; wording to be reviewed by the
maintainer.]

## Amendment, 2026-12-29: crash reports on macOS; what was never built

Entered by the coordinator; the maintainer approved the clause of `rust.md` it needs and its visible consequence that day ("셋다 권장으로"); wording to be reviewed by them.

1. **The Confirmation's CI job was never built.** "A CI job on each system aborts a child process that holds a marker pattern … and asserts that no file on the machine holds the marker afterwards" (above) does not exist in `.github/workflows/ci.yml`. The claims of this record have rested on its unit tests and on reading. For macOS that is now replaced by a measurement and a step (below), and a macOS CI step is added after the step merges: the child case with the step on (exit status 70), a control without it (a death by signal), then the user's and the system-wide `DiagnosticReports` waited for as kitty's CI waits for a killed process (2 seconds, then each second up to 90): the control's report and none of the hardened copy. The two runs are two copies of the test binary under two names, because a report is named by its executable's file name (measured 2026-12-29). For Windows the question is measured in the guest with the capture process's design (ADR-0032's amendment, point 5); nothing is claimed here until then.
2. **What a macOS crash report holds, measured on macOS 26 with core dumps off:** no heap byte and no stack byte, but the crashed thread's general registers, the faulting address and a few bytes of code: tens of bytes that inside a pixel loop can be pixel bytes; never a picture. The host has been in that position since its first release.
3. **The step.** `harden` installs, in release builds on macOS, a handler for the nine signals that make a core-dumping death (the seven of a fault, an abort and a trap, with SIGQUIT and SIGEMT), with an alternate stack; its whole body writes one fixed line to standard error and calls `_exit`. Measured: with it no report is written for a bad write, an abort, a trap, a fault on a second thread and a signal sent from outside, with and without the hardened runtime; XNU makes a report only for a death by a core-dumping signal, a code-signing kill or an exit reason that asks for one. Precedent: LLVM installs `_exit` handlers for its crash signals to disable crash reporting. The route this record listed as unverified (removing the task's exception ports) was measured NOT to suppress the report: it moves to the system-wide folder.
4. **Debug builds skip the step** (a capture start does not: the amendment of 2026-12-30 below), as Linux's not-dumpable step is skipped: a development crash keeps its report (this record's own driver: developers must still be able to debug a build).
5. **What the user sees:** a release Garim that faults on macOS ends silently: no "quit unexpectedly" dialog; the tray icon goes, and applications get the extension's "Garim is not running" frame. The log file of ADR-0032 is what a report of a fault then has.
6. **Limits; no handler stops these reports:** SIGKILL; code-signing kills; guard exceptions and the path of `abort_with_payload`; resource diagnostics (the system writes one for any process over its processor limit: they hold stack samples and machine facts, no register state and no memory: read on 2026-12-29); a stack overflow on a thread with no alternate stack (that is ANY thread the Rust runtime did not start: the AVFoundation capture queue, where pixels are converted, and ONNX Runtime's threads among them, not only a system library's); a fault before the step; reports made without a crash (a hang or a spin report) are not measured. Handlers do not survive `exec`: a capture process calls `harden` itself.
7. **The camera extension is outside the step.** It forwards the fed frame by reference and never reads its pixels (`SinkStreamSource.swift`, `FramePolicy.swift`, `StreamSource.swift`), which a source test holds; its own per-pixel loops run only over its grey and its not-running pictures. A handler there would cost the one trace a user's "the camera stopped" leaves, and buy nothing. Not read: what Apple's frameworks do inside `stream.send`.

## Amendment, 2026-12-30: a capture start performs every step, whatever the build

Entered by the coordinator; wording to be reviewed by the maintainer. It narrows item 4 of the amendment above ("Debug builds skip the step"); it weakens nothing.

1. **A process started as a capture process performs the fatal-signal step also in a debug build.** ADR-0032's amendment (point 5) says the child opens no camera unless that step succeeded, and has no clause for a debug build; item 4 above would have let a debug child open a camera with the step skipped, which `Report::all_done()` counts as done. A capture start is the one start whose whole job is to hold camera pixels, so item 4's driver (a developer must be able to debug a build) is kept for the host and given up for the child.
2. **The child reads its own state back before it touches anything else** and refuses with 2 when the step is not in place: on macOS the core limit is zero and each of the nine signals has the step's handler (not the default action, not ignored, not another handler); on Windows the child already re-reads its two values.
3. **Cost, stated:** a debug capture child that crashes leaves no crash report, and its stack overflow prints the handler's fixed line, not Rust's message. The host of a debug build keeps its report as before. On Windows and Linux nothing changes: no step is skipped there by the build (Linux's not-dumpable step stays skipped in debug builds; no capture process exists on Linux).
4. **Where:** the call that completes the step for a capture start is made by `main` after it has seen the capture argument and before the entry; `harden`'s documentation says so with the change that makes it (the macOS lane's slice 3a).
