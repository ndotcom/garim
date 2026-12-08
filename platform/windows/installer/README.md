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
| 7 | Refused; nothing was changed. The log has one line `garim-refusal: <token>`: `dir` (a directory other than `C:\Program Files\Garim` was given), `acl` (that directory, or a directory under it, exists and someone other than an administrator could have made it, grants anyone but administrators more than read and execute, cannot be listed or read, or is a junction or a link; or Program Files itself grants others more than read and execute or has another owner), `runtime-missing` (Microsoft's Visual C++ runtime is missing or older than ONNX Runtime needs), `downgrade` (a newer Garim is installed). |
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

## When another program holds a filter

A browser or a meeting app that has listed cameras keeps Garim Camera loaded
until its last window closes. Setup does not yet look for that itself, so
what happens is Inno Setup's own behaviour (it never closes the program):

- a silent upgrade cannot replace the held file, aborts and rolls back
  (exit 5);
- an upgrade in its window shows Inno Setup's box, whose "Skip" keeps the old
  filter while Setup ends with exit 0: host and filter may then be of
  different versions until Setup runs again;
- the uninstaller removes the registration, leaves the held filter file and
  its directory, and ends with exit 0.

Close every browser and meeting app before installing, upgrading or
uninstalling.

## Known limits

- Nothing of Garim has been run on Windows 10; the x64 setup program
  allows it from build 19044 on.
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
