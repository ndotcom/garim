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
