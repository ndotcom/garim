---
status: "accepted"
date: 2026-12-01
decision-makers: [maintainer]
consulted: []
informed: []
---

# The host finds the ONNX Runtime library and the model inside its own installation, at fixed places beside the executable

## Context and Problem Statement

`garim-vision` loads the ONNX Runtime only from an absolute path
(ADR-0007) and the model from a path it is given. In development the
paths come from a test variable and the source tree. Nothing says where
a shipped host finds either file, what it does about a file that was
replaced, or what `Garim.app` must contain for macOS to ask for the
camera. `garim-app`'s `main` cannot be written until this is decided
(phase 2, part 2). ADR-0003 decides direct distribution and ADR-0009 the
architectures; neither gives a layout.

## Decision Drivers

- Invariant 3 and ADR-0007: the library is loaded by absolute path and
  never by search order or from an environment variable.
- A signed installation must stay valid: code in code places only.
- No new tool or dependency where an existing build file does the job.
- The camera prompt must be attributed to Garim, not to a terminal.

## Considered Options

1. **Fixed places relative to the executable, per system; nothing else
   is searched.**
2. A search list (an environment variable, then beside the executable,
   then system directories), as the Cap project does.
3. The model compiled into the binary (`include_bytes!`), the library
   beside the executable.

## Decision Outcome

Chosen option: "1", because one place per file is the only form in
which "loaded by absolute path" cannot be redirected; option 2's
variable and system directories are the search ADR-0007 forbids;
option 3 moves the model out of `models/`, where the licence check and
the manifest's hash look for it.

Places, resolved from `std::env::current_exe()` (canonicalised):

| System | Runtime library | Model |
| --- | --- | --- |
| macOS | `Garim.app/Contents/Frameworks/libonnxruntime.dylib` | `Garim.app/Contents/Resources/models/yunet/…onnx` |
| Windows | `onnxruntime.dll` in the executable's directory | `models\yunet\…onnx` under it |
| Linux | `../lib/garim/libonnxruntime.so` | `../share/garim/models/yunet/…onnx` |

- macOS follows Apple's "Placing content in a bundle" (dylibs in
  `Contents/Frameworks`, data in `Contents/Resources`; code places hold
  only code) and obs-backgroundremoval 1.1.13
  (`cmake/FetchOnnxruntime.cmake` L56-67). Windows follows Microsoft's
  "Dynamic-link library security" ("specify a fully qualified path").
  Linux is the `usr/bin`, `usr/lib`, `usr/share` layout of AppImage and
  of distribution packages; the binary holds no absolute path.
- **A development build** takes both paths from the command line
  (`--onnxruntime <absolute path> --model <path>`), accepted only by a
  build with debug assertions. No environment variable names either
  file in any build. On Windows the library's path is refused before
  the load when it is written with `/` (the error's kind is
  `before-load`; amendment of 2026-12-08 below).
- **Integrity.** The host computes the model's SHA-256 before loading it
  and refuses a file whose hash differs from the one compiled in from
  `models/MANIFEST.toml` (`Fatal`, neutral output, reported). The
  library is covered by the platform's signature (the macOS bundle seal,
  Authenticode with the installer) and is not hashed by the host.
  Precedent is thin: obs-backgroundremoval and Cap check hashes at build
  or download time only and rely on the package at run time; Garim adds
  the model check because the file is small and the hash already exists.
- **The macOS host is `Garim.app`'s main executable.** It replaces the
  command-line container tool, as `platform/macos/README.md` already
  says of lane B1. The bundle's `Info.plist` gains
  `NSCameraUsageDescription` (text through `i18n`, with A4) and the
  hardened-runtime camera entitlement. The bundle is assembled by the
  existing CMake project in `platform/macos/`, which already writes the
  `Info.plist`; no bundler crate is added.

### Consequences

- Good, because the absolute path the loader needs has one source.
- Good, because a replaced model is refused before it is run.
- Bad, because a development run needs two arguments, and the Linux
  layout fixes the package shape before phase 5 chooses the formats.
- License consequence: `sha2` (MIT OR Apache-2.0) becomes a dependency
  of `garim-app` for the model's hash; `license-auditor` confirms it.

Accepted with this ADR (maintainer, 2026-12-01): the hash check and
its dependency; that a bare binary started from a terminal on the Mac
has its camera request charged to the terminal ("responsible process"),
so development runs prompt for the terminal, not for Garim;
`privacy-invariants.md` gains a sentence allowing the host to read
these two files from its installation.

### Confirmation

- Unit tests of the path resolution for each system's layout, from a
  given executable path (no file access).
- Tests: a model with one byte changed is refused and the output is
  neutral; a release build ignores the development arguments.
- The release check opens the built bundle or archive and asserts both
  files are at their places and nowhere else.

## Amendment, 2026-12-02: the Linux camera helper

The helper's program is to lie beside the host's (`garim-camera-helper`
in the executable's directory), and the host is to name it from there
and from nowhere else: not from an argument, a variable or the
settings file (the app's `install` module, with the setting itself;
not built yet).
Its autostart entry is not installed: the host writes it when the user
turns the start by a reader on and removes it when they turn it off
(ADR-0022). Garim has no uninstaller; a package's removal leaves a
user's entry behind, which starts nothing once the helper's program is
gone (`TryExec`).

## Amendment, 2026-12-05: the landmark model (ADR-0024)

The face landmark model that ADR-0024 adds is found and checked as the
detector's model is: it lies beside it in the installation, at the place
this ADR fixes for models, and the host refuses a file whose hash differs
from the one compiled in from `models/MANIFEST.toml` before it is used.
The packaging scripts carry the file from the slice that first loads it;
until then nothing is added to a package. Accepted with ADR-0024
(maintainer, 2026-12-05).

Note, 2026-12-05 (the coordinator; wording to be reviewed by the
maintainer): "the slice that first loads it" is slice S1d as a whole. It
is built as two pull requests: the first makes the host able to find,
check and build the landmark model (only the self-check builds it) and
changes the packaging with it; the second makes the loop use it. No
release is cut between the two.

## Amendment, 2026-12-08: where the Windows library's own imports are searched

The host finds the ONNX Runtime library at the place this ADR fixes. The
library in turn imports Microsoft's C++ runtime (`msvcp140.dll`,
`msvcp140_1.dll`, `vcruntime140.dll`, `vcruntime140_1.dll`), which Garim
does not ship (maintainer, 2026-12-08: the installer checks that it is
installed). By the standard search order Windows would look for those also
in the current directory and on `PATH`, so a file of that name planted
there would run inside Garim. The host therefore loads the library with its
imports searched only beside it and in the system directory, and removes
the current directory from the process's search (ADR-0018's and ADR-0007's
amendments of this day).

Measured in the Windows guest on 2026-12-08 (ONNX Runtime 1.31.0,
win-arm64, CPU provider, Process Monitor 4.13): after its own load the
library loads one library by name, `DXCore.dll`, looked up directly in the
system directory; system libraries it calls bring in a few more, each
looked for in the program's directory and then found in the system
directory; creating a session and one run load nothing; nothing was
searched in the current directory or on `PATH`. Not measured: provider
libraries (Garim requests the CPU provider only), and a machine whose
system directory lacks the runtime.

What remains, stated: a module that was loaded into the process earlier (a
graphics driver, an input method, a camera vendor's component) and brought
its own `msvcp140.dll` is what ONNX Runtime binds to, whatever the flags;
the process-wide call would not prevent that either. Loading the runtime
before the window exists would close most of it and is not done in 0.1.0.
A machine whose only copy of the runtime is on `PATH` no longer runs
Garim's inference; the installer's check names the missing runtime.

## More Information

Relates to ADR-0003, ADR-0007, ADR-0009, ADR-0018 (proposed). Sources:
Apple, "Placing content in a bundle" and TN2206; Microsoft Learn,
"Dynamic-link library security"; AppImage packaging guide;
obs-backgroundremoval 1.1.13 `cmake/FetchOnnxruntime.cmake` and
`src/ort-utils/ort-session-utils.cpp`; `ort`'s linking guide; Apple,
"Requesting authorization to capture and save media".

## Note, 2026-12-02: the installer tells the Windows filter where the host is

On Windows the installer writes the host executable's full path to
`HKEY_LOCAL_MACHINE\SOFTWARE\Garim`, value `HostPath` (`REG_SZ`), sets the
key not to be virtualized (`REG_KEY_DONT_VIRTUALIZE`), and installs into a
directory that carries no low integrity label (a program whose file is
labelled low starts at low integrity whoever starts it). [Changed 2026-12-09: see the amendment 'the host's path stays a registry value'.] Garim Camera's
filter starts the host from that value and from nowhere else (ADR-0021,
amendment "the filter starts the host"). Order of work: the installer
writes the value only once ALL of these hold (amended on 2026-12-02: the
first alone would let an installer start a host that never quits and that
nothing on screen accounts for): the app accepts the argument the filter
passes (`--started-by-camera`) and ends silently when another instance
runs; a host started that way quits by itself when no reader is known
(ADR-0012 rule 2: 30 s); something on screen accounts for a running host
(a tray); a start by hand while such a host runs is answered; and on
Windows a reader's count may start the loop; and the maintainer has
decided what a host with no window and no tray does under "show as is",
and that is built (a tray that could not be made is not covered by "a
tray accounts for a running host"). The app accepts the argument since
2026-12-02: a host started by the filter takes the one-instance lock and,
until a host without a window is built, ends at once with one log line
and nothing shown.
The value names a file on a fixed local disk by drive letter; the filter
refuses anything else. The names are provisional until
the installer's design, which may instead have the filter find the host
beside its own module. [Changed 2026-12-09: see the amendment 'the host's path stays a registry value'.]

## Amendment, 2026-12-09: the host's path stays a registry value; what its conditions are

**Decision.** The filter goes on reading the host's path from the value Setup
writes. The other option, the host beside the filter's own module, is what
every in-process component the Windows lane read does: OBS's virtual camera
(`d6101e1a`, `placeholder.cpp` L89-106; it starts nothing), akvirtualcamera
(`9cf77ae6`; starts `AkVCamAssistant.exe` from the DLL's folder), 7-Zip's
shell extension (`d3296e39`, `CompressCall.cpp` L74-84), TortoiseGit's
(`6f26b379`), PowerToys (`5ffe2b9b`), nppShell (`9a8aeb62`); none checks more
than existence. 7-Zip (`Path`), TortoiseGit (`ProcPath`) and Git for Windows
(`InstallPath`, `install.iss` L156-161) write path values, read by the
installer or other vendors' programs; no reader in the vendor's own in-process
code was found. A registry-driven start exists only where there is no module
to stand beside (Chromium's native messaging, `79d1ed6b`). Garim's filter is
the outlier and stays one: (a) it is built and tested (#256); the other is a
rewrite of the start step plus two ADRs for nothing a user would notice; (b)
the path stays a text Garim writes, while `GetModuleFileNameW` returns "the
same format that was specified when the module was loaded" (a `\\?\` form is
possible and today's rule refuses it; an 8.3 form passes; truncation must be
refused); (c) the value is a per-machine switch an administrator holds: remove
it and the camera no longer starts Garim on that machine; (d) a development
filter registered from a build tree starts nothing; (e) the layout
`filters\..` would become a contract. "Beside the module has no switch" is not
a reason: a compile-time flag would stage it as well. Against the value: two
records of where Garim is (the COM registration and the value), drifting only
by hand with the fixed directory (`{commonpf64}\Garim`, `/DIR=` refused).

**`REG_KEY_DONT_VIRTUALIZE` is dropped.** Microsoft Learn, "Registry
Virtualization",
https://learn.microsoft.com/en-us/windows/win32/sysinfo/registry-virtualization
(updated 2025-04-15, read 2026-12-09): "REG_KEY_DONT_VIRTUALIZE: This flag
disables write registry virtualization. If this flag is set and a create key
or set value operation fails because the caller does not have sufficient
access right to the parent key, the registry fails the operation. If this flag
is clear, the registry attempts to write the key or value in the virtual
store." "If the caller does not have write access to a key and attempts to
write a value to it or create a subkey, the value is written to the virtual
store." Per user it is "redirected to a per-user location within the user's
profile known as the virtual store (HKEY_USERS\\\<User
SID>_Classes\VirtualStore\Machine\Software)". "If the caller reads from a key
that is virtualized, the registry presents a merged view of both the
virtualized values (from the virtual store) and the non-virtual values (from
the global store) to the caller." "Note that virtual values take precedence
over global values when present." "Registry virtualization is enabled only for
the following: 32-bit interactive processes. Keys in
HKEY_LOCAL_MACHINE\Software. Keys that an administrator can write to."
"Registry virtualization is disabled for the following: 64-bit processes. ...
Processes that have requestedExecutionLevel specified in their manifests." The
flag is set with "the Reg.exe command-line utility FLAGS option" (no API
named); Inno Setup has no flag for it.
Conclusion (ours; the page does not say it in one sentence): the flag would
stop a virtualized process of some user from planting a `HostPath` in that
user's virtual store; such a value is presented only to processes with
virtualization enabled, and the filter refuses such a token before it reads
the value (`platform/windows/src/host_start.cpp:44-45`,
`Refusal::Virtualized`; the fact read at `:133-137`,
`TokenVirtualizationEnabled`). Every other reader reads the global store,
which only an administrator writes. The flag adds nothing, and the refusal is
therefore REQUIRED, held by `platform/windows/tests/host_start_test.cpp`:
`each_row_refuses_alone`, `all_rows_passing_is_no_refusal`,
`two_refusals_read_only_the_first_fact` (about L146),
`the_virtualization_reader_reads_an_enabled_token` (L1012-1045; it asserts on
a really virtualized token only with `--expect-virtualized` on a logged-on
desktop: run on the guest for #256, repeated before the switch). Not verified:
that `TokenVirtualizationEnabled` is true for exactly the processes the page's
scope lists; a virtualized 32-bit reader's read of the 64-bit view
(`RRF_SUBKEY_WOW6464KEY`), which the refusal makes moot.

**The low integrity label.** Setup's directory check reads owner and DACL only
(`platform/windows/installer/garim.iss:487-516`). A label check is a gate
before the switch, its own small change, in every Setup: a low label on
`garim-app.exe` also lowers a start from the Start menu. With owner and DACL
held to administrators, only an administrator could have set one.

**The chain before the release Setup may pass the define**, in order (none is
on main): (1) the tray's presence on Windows, closing hides (planned, to a
branch); (2) `reader_demand` yes on Windows (with 1); (3) a host started by
the camera stays alive with no window and leaves when no reader is known
(ADR-0012 rule 2: 30 s; the UI lane's, after 0.1.0); (4) "show as is" for a
host with no window and no tray, decided by the maintainer and built; (5) the
installer's half, off; (5a) the label gate (not built); (6) the switch: this
amendment, the guest run with `--expect-virtualized`, a real reader's graph
starting the real host on the guest (never run), then the release Setup passes
the define and every Setup removes the value at `ssInstall` and uninstall,
with `privacy-reviewer` on the switch itself.

Entered by the coordinator on 2026-12-09 from the Windows lane's plan and its red team's readings, under the maintainer's delegation; wording to be reviewed by them. The release Setup writes no `HostPath` and nothing changes for a user by this amendment.
