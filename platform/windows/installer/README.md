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
   builds put their output.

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
| 1 | Not this machine: the other architecture, or a Windows older than 10 22H2 (x64) or 11 (arm64). |
| 7 | Refused; nothing was changed. The log has one line `garim-refusal: <token>`: `dir` (a directory other than `C:\Program Files\Garim` was given), `acl` (that directory exists and someone other than an administrator could have made it), `runtime-missing` (Microsoft's Visual C++ runtime is missing or older than ONNX Runtime needs), `downgrade` (a newer Garim is installed). |
| 5 or 4 | Failed during installation and rolled back. A registration that reports success but writes nothing logs `garim-readback`. |

No log is written unless `/LOG` is given, so a run that fails in its window
leaves none: to report a problem, run Setup again with `/LOG="<file>"`.

The uninstaller returns its exit code before the copy of itself that does
the work (`_unins.tmp`, in a temporary directory) has finished removing
files; a caller that checks the result waits for that process to end.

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

- A failed upgrade is not undone: Inno Setup does not restore files that
  existed before the run. Every registry key still names a file that exists,
  and running Setup again repairs it.
- A machine whose Microsoft C++ runtime wrote no registry key (installed by a
  means other than Microsoft's package) is refused until Microsoft's package
  is installed.
- On Windows on ARM the `arm64` runtime key is required; whether Microsoft's
  x64 package alone writes it has not been seen, so such a machine is told to
  install the ARM64 package.
- A first install that fails while copying removes Garim Camera's
  registration from both registry views, also one a developer made with
  `scripts/register.ps1`; run that script again afterwards.
