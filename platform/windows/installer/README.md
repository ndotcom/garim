# Garim's Windows installer

`garim.iss` is the Inno Setup 6.7 script of Garim's setup program, one per
architecture (`x64`: the x86 and the x64 filter; `arm64`: the x86 and the
Arm64X filter). `../scripts/package.ps1` stages the files and compiles it;
see `../README.md`, "Installer", for what is staged and checked.

## Build and test

CI builds and tests the installer on both Windows runners with
`scripts/tests/installer.tests.ps1` (run from `platform/windows`):

```powershell
scripts/tests/installer.tests.ps1 -Arch x64 -Only RuntimeOnRunner
scripts/tests/installer.tests.ps1 -Arch x64 -Only Compile
scripts/tests/installer.tests.ps1 -Arch x64 -SourceUrl https://github.com/<owner>/<repository>
```

By hand, in a Windows test machine (never one with a Garim you want to keep:
each test removes every trace of Garim first), from an elevated shell:

1. Install Inno Setup 6.7.1 (`winget install --id JRSoftware.InnoSetup
   --exact --version 6.7.1`) and PowerShell 7.
2. Build the filters (`scripts/build.ps1`), the release host with the static
   C runtime and the test host (`cargo build --release -p garim-app`,
   `cargo build -p garim-vcam --example section_host`), fetch ONNX Runtime
   (`scripts/fetch_onnxruntime.py`) and generate `THIRD_PARTY_LICENSES.html`
   at the repository's root.
3. Run the three lines above, with `-OutDir <dir>` and `-OnnxRuntime <dir>`
   (or `GARIM_INSTALLER_ORT_DIR`); the other paths default to where the
   builds put their output. By hand, `-Only RuntimeOnRunner` only prints
   the Microsoft C++ runtime's registry keys: installing Microsoft's package
   or planting a key, which nothing undoes, happens only on a CI runner. A
   machine without the runtime needs Microsoft's package installed first.

## Running Setup without a window

One command line, for Setup and for the uninstaller alike:

```powershell
garim-<version>-windows-<arch>-setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG="<file>"
"C:\Program Files\Garim\unins000.exe" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART /LOG="<file>"
```

Without `/SUPPRESSMSGBOXES` a silent run still shows its error and refusal
boxes and waits for a click.

Exit codes:

| Code | Meaning |
| --- | --- |
| 0 | Installed. |
| 1 | Not this machine: the other architecture, or a Windows older than build 19044 (x64: Windows 10 21H2, the build of Windows 10 Enterprise LTSC 2021) or 22000 (arm64: Windows 11). Also a second Setup started while one is running, in a silent run (below). |
| 7 | Refused; nothing was changed. The log has one line `garim-refusal: <token>`: `close-applications` (the command line asks Setup to close programs: `/CLOSEAPPLICATIONS`, `/FORCECLOSEAPPLICATIONS`, or a `/LOADINF=` file whose `[Setup]` section sets `CloseApplications` or `ForceCloseApplications`, which turns closing on), `dir` (a directory other than `C:\Program Files\Garim` was given), `acl` (that directory, or a directory under it, exists and someone other than an administrator could have made it, grants anyone but administrators more than read and execute, cannot be listed or read, or is a junction or a link; or Program Files itself grants others more than read and execute or has another owner), `runtime-missing` (Microsoft's Visual C++ runtime is missing or older than ONNX Runtime needs), `downgrade` (a newer Garim is installed), `in-use` (a running program holds Garim or one of its filters, below). Cancel on the Preparing page of a refused run in a window ends Setup with 7 too. |
| 5 or 4 | Failed during installation and rolled back. A registration that reports success but writes nothing logs `garim-readback`. |

No log is written unless `/LOG` is given, so a run that fails in its window
leaves none: to report a problem, run Setup again with `/LOG="<file>"`.
That file is written by Inno Setup and holds temporary paths that contain
the Windows user name; the rule that the log names no user, path or
program holds for Garim's own lines (`garim-...`), not for Inno Setup's.

Only one Garim Setup runs at a time (`SetupMutex`). A second one shows
Inno Setup's message that Setup is already running, with OK to try again
and Cancel; in a silent run with `/SUPPRESSMSGBOXES` it answers Cancel and
exits with 1, the code that otherwise means "not this machine".

Versions are `MAJOR.MINOR.PATCH`; `package.ps1` refuses a pre-release
version such as `0.2.0-rc.1`, which Setup's version comparison would take
for higher than `0.2.0`.

The uninstaller returns its exit code before the copy of itself that does
the work has finished removing files: it copies itself to `_unins.tmp` in a
new directory under the temporary directory and runs that copy (Inno Setup
6.7.1, `Setup.Uninstall.pas`, `RunFirstPhase`). A caller that checks the
result waits until that process has ended and `unins000.exe` is gone.

The uninstaller's exit codes: 0 removed; 1 not removed, which is a refusal
because a program holds Garim's files (the log, if one was asked for, has
`garim-refusal: in-use` and `garim-holders: <value>`, below), and is also
what "No" at its confirmation gives, and the code of a second Setup
started while one runs. Only the log tells them apart. A refused uninstall removes nothing: the
directory, the registration and the uninstall entry stay.

## When another program holds Garim's files

A browser or a meeting app that has listed cameras keeps Garim Camera loaded
until its last window closes, and a running Garim holds its own host.
Before it writes anything, Setup (and the uninstaller, before it removes
anything) checks the host (`garim-app.exe`) and both filters: it opens
each for write, sharing everything, writing nothing (the probe of
Chromium's installer). A sharing violation means held. It probes all
three once a second, up to five times, as Inno Setup's own copy retries
a held file; a program that lets go within those four seconds is waited
out. If a file is still held, the run is refused with `in-use`, and
Setup closes no program, ever. A command line that asks Inno Setup to
close programs (`/CLOSEAPPLICATIONS`, which would turn on its own
close-applications step whatever the script says, or the same through a
`/LOADINF=` file) is refused before anything else with
`close-applications`. Besides reading the switches and the file, Setup
asks Inno Setup whether it started its Restart Manager session at
start-up (`RmSessionStarted`), which holds even if the file changed after
Inno Setup read it.

A guarded file with the read-only attribute cannot be opened for write
(error 5): the probe counts it as not held, and the copy's own handling
meets it.

The sentence names what holds the files, read with Windows' Restart
Manager:

| `garim-holders:` | What the sentence says |
| --- | --- |
| `garim` | Garim is open: quit it from its tray icon. |
| up to three names, joined by `; ` | The programs of this user's session, by the names Windows gives them; "and others" when there are more than three. |
| `other-account` | A program of another account (or of a session Windows cannot tell) holds them; also every holder when Setup runs in session 0 (as SYSTEM, from a scheduled task or over SSH), where other accounts' services and tasks run too, so nobody is named there. |
| `unknown` | Nobody could be named: Restart Manager did not answer, listed only services, or listed a program with no usable name. |

What is read, shown and logged: the display names of programs that hold
those three files in the installing user's own session. They are shown
to that user, and written to the log only when the caller asked for one
with `/LOG`; Inno Setup itself logs the sentence too (`PrepareToInstall
failed: ...`), so the names appear there a second time. A program of
another session is never used, shown or logged. No process id, path or
session is logged. A name is cut to what follows its last backslash;
control characters (U+0000 to U+001F, U+007F to U+009F), the line and
paragraph separators U+2028 and U+2029, the direction marks U+200E,
U+200F, U+202A to U+202E, U+2066 to U+2069 and U+061C, the zero-width
characters U+200B to U+200D and U+2060, U+FEFF, and `/`, `:`, `;`, `%`
and `&` become spaces; it is cut to 60 characters and trimmed.
Nothing is sent and nothing is kept. Garim is recognised by its host's
file name (`garim-app`: measured on Windows 11, a console program of
that file name with no version resource is named so).

Other installers show the list differently. Inno Setup's own
close-applications page lists the holders it finds, one per line, uncut,
each that needs no restart of Windows (`Setup.WizardForm.pas` L2084-2091
at tag is-6_7_1).
Git for Windows' Inno Setup script lists every process Restart Manager
returns, with its process id, on a page of its own
(`git-for-windows/build-extra` at 2bfb43d6: `installer/install.iss`
L670-705, `installer/modules.inc.iss` L298-323). Garim's sentence is one
line on the Preparing page or in a message box, so it names three and
says "and others" (the rest are named at the next run); a name is
another program's text, so it is cut at 60 characters; and services and
critical processes are left out, because the sentence asks to close a
program's windows and a service has none (on Windows on ARM the
translation-cache service XtaCache is listed beside every x86 holder).

In a window the refusal is the Preparing page with Cancel only; there is
no retry inside the run: close the programs and run Setup again. The
uninstaller shows the sentence in a message box when it runs with a
window (from Windows' Installed apps); a silent uninstall (`/SILENT` or
`/VERYSILENT`, as Windows' quiet uninstall runs it) shows nothing, logs
and exits with 1.

## Known limits

- Nothing of Garim has been run on Windows 10; the x64 setup program
  allows it from build 19044 on.
- The in-use check was measured with Microsoft Defender on Windows 11
  ARM64 build 26300: a loaded filter, the running host and a reader that
  shares no write access were found held; an Explorer window on the
  folder, a Properties sheet on a filter and a file just written were
  not. No measurement exists for Windows 10 or for another scanner. A
  scanner that holds a file without write sharing for longer than about
  four seconds gives a refusal that running Setup again clears.
- A reader that shares read and delete but not write, and holds a file
  longer than about four seconds, is refused although its file could
  have been deleted (its delete succeeded on Windows 11).
- While it probes, the Preparing page does not repaint, for about four
  seconds at most; Cancel pressed then is acted on afterwards (exit 7).
  There is no retry inside a run: close the programs and run Setup again.
  After Garim is closed, a second run may name another program that still
  holds a filter: each run names what holds the files then.
- Between the check and the copy a program can still load a filter. It
  then meets Inno Setup's own handling of a file in use: with
  `/SUPPRESSMSGBOXES` a silent run exits 5 (without it, Inno Setup's own
  in-use box is shown even in a silent run); a first install is then
  removed; an upgrade can leave the files already copied beside older
  ones; run Setup again. In a window Inno Setup's box offers "Skip",
  which keeps the old filter beside the new host until Setup is run
  again. The filters are copied first, so a silent run that fails there
  has not yet replaced the host or ONNX Runtime.
- A failed upgrade is not undone: Inno Setup does not restore files that
  existed before the run. Every registry key still names a file that exists,
  and running Setup again repairs it.
- A machine whose Microsoft C++ runtime wrote no registry key (installed by a
  means other than Microsoft's package) is refused until Microsoft's package
  is installed.
- On Windows on ARM the `arm64` runtime key is required; whether Microsoft's
  x64 package alone writes it has not been seen, so such a machine is told to
  install the ARM64 package.
- A first install that fails removes Garim Camera's registration from a
  registry view only when it names this installation's filter; a
  registration naming another file (one a developer made with
  `scripts/register.ps1`) is kept in that view. When the failure comes at
  registration, the install's own x86 filter may already have registered
  over it in the 32-bit view, and the rollback then unregisters that; run
  the script again afterwards.
- A first install whose uninstall entry is gone while an earlier Garim's
  files and registration are still in place, and that then fails, removes
  that registration: it names this installation's filter. Running Setup
  again restores it.
- A directory under `C:\Program Files\Garim` whose name ends in a space or
  a dot (one made with a `\\?\` path), or whose path is longer than
  `MAX_PATH`, is refused: Setup lists it but cannot read it, since Windows'
  path normalisation hides such a name from ordinary calls and Inno Setup's
  Setup does not declare itself long-path aware (its manifests,
  `SetupLdrAndSetup.XPTheme-*.manifest` in Inno Setup 6.7.1's source, carry
  no `longPathAware`). Remove that directory and run Setup again.
- Setup's check (Pascal, in `garim.iss`) is exercised only by the tests that
  run Setup on a machine; `scripts/check_install.ps1`'s check, written
  separately to the same rule, is also tested on synthetic descriptors.
- An existing `C:\Program Files\Garim` (or a directory under it) whose
  owner or access rules someone other than an administrator could have set,
  or that grants anyone but administrators more than read and execute, or
  that cannot be listed, is refused, not repaired; so is a Program Files
  directory that grants more than read and execute to others or is owned
  by anyone but Administrators, SYSTEM or TrustedInstaller: see
  [ADR-0027](../../../docs/adr/0027-the-windows-installer-is-inno-setup-per-machine-and-ships-no-microsoft-runtime.md).
- The owner rule (Administrators, SYSTEM or TrustedInstaller) was measured
  against the Windows policy "System objects: Default owner for objects
  created by members of the Administrators group" (`nodefaultadminowner`):
  on Windows 11 ARM64 build 26300, in an administrator's SSH log-on, a
  directory made under Program Files was owned by the Administrators group
  with the value absent, with the value 1 (in a new log-on and after a
  restart), with UAC off, and with UAC off and the value 1. Not measured:
  an interactive log-on elevated through the UAC prompt, a domain policy,
  Windows 10. If Setup ever refuses with `acl` a directory an earlier Garim
  Setup made, its log line gives the reason (the owner); that is a fault to
  report.
