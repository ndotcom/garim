---
status: "proposed"
date: 2026-12-01
decision-makers: []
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
name (the maintainer's change, with this ADR).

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
- `privacy-reviewer` on the change; the spike scripts' machine-wide
  switches are no longer required for a run.

## More Information

Relates to ADR-0008 (the requirement), ADR-0007 (the other first action
of `main`). Precedents: OpenSSH `openbsd-compat/platform-tracing.c`,
`ssh-agent.c`; GnuPG `common/sysutils.c`; KeePassXC
`src/core/Bootstrap.cpp`; LLVM `lib/Support/Unix/Process.inc` and
`Windows/Process.inc`; Linux `fs/coredump.c`; core(5); Microsoft Learn
on `SetErrorMode`, `WerSetFlags` and "Collecting user-mode dumps".
