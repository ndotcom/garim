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

`-Only Compile` also runs the other architecture's Setup, so it needs an
elevated shell and a machine without Garim; it shows the refusal of the
wrong processor, and no test reproduces a Windows below a Setup's minimum.
On a machine of the other architecture (`-Arch x64` on Arm) that one check
is skipped.

By hand, in a Windows test machine (never one with a Garim you want to keep:
each test removes every trace of Garim first), from an elevated shell:

1. Install Inno Setup 6.7.1 (`winget install --id JRSoftware.InnoSetup
   --exact --version 6.7.1`) and PowerShell 7. `garim.iss` compiles with
   Inno Setup 6.7.1 to 6.7.4 and refuses a newer one (below, "An update
   started by Garim").
2. Build the filters (`scripts/build.ps1`), the release host with the static
   C runtime and the test host (`cargo build --release -p garim-app`,
   `cargo build -p garim-vcam --example section_host`), fetch ONNX Runtime
   (`scripts/fetch_onnxruntime.py`) and generate `THIRD_PARTY_LICENSES.html`
   at the repository's root.
3. Run the three lines above, with `-OutDir <dir>` and `-OnnxRuntime <dir>`
   (or `GARIM_INSTALLER_ORT_DIR`); the other paths default to where the
   builds put their output. `-Only RuntimeOnRunner` prints the Microsoft
   C++ runtime's registry keys and fails when the machine's architecture
   has no key of 14.40 or later
   (`HKLM\SOFTWARE\[Wow6432Node\]Microsoft\VisualStudio\14.0\VC\Runtimes\<arch>`):
   the tests need a machine, or a runner image, with Microsoft's C++
   runtime installed. No test installs it, and no test downloads anything.

## The icon

The host, `garim-app.exe`, carries the app icon as a resource: its build
script (`crates/garim-app/build.rs`) writes the compiled resource from
`assets/icon/garim.ico` itself, with no resource compiler, and hands it to
the linker. Setup, its uninstaller and Garim's entry under Installed apps
use the same icon (`SetupIconFile`, `UninstallDisplayIcon`); the
Start-menu entry names no icon of its own and takes the executable's. The
device test `the_installed_host_carries_the_app_icon` holds this on an
installed release build.

## Who Setup says made it

The publisher's name, Netwalk Studio, and its address,
`https://netwalk.me`, are stored in Garim's uninstall entry (`Publisher`,
`URLInfoAbout`), which Windows' lists of installed programs read; Setup
itself never opens the address. What they showed on Windows 11 (ARM64,
build 26300, 2026-12-09): Settings > Apps > Installed apps shows the
publisher's name on Garim's row and no link; the classic Programs and
Features list shows the name in its Publisher column and, with Garim
selected, the stored address under both "Help link" and "Support link".
Windows fills those two labels from the one `URLInfoAbout` value.

The entry itself holds no support or updates link, contact, phone,
readme or comment: the app's About gives the homepage and a contact, and
Garim has its own opt-in update check.

The file properties of Setup and its uninstaller name the same publisher
with the copyright line
`Copyright © 2026 Netwalk Studio. GPL-3.0-or-later.`, the macOS bundle's
line (a test keeps the two equal). On the same system, the Details tab of Setup's file properties
showed the file description "Garim Setup", the file version, the product
name and version and the copyright line. Setup is not
Authenticode-signed, so the name is what the file states about itself;
Windows has not verified it. Setup's file version is Garim's version
with a fourth part 0 (`0.1.0.0` for `0.1.0`). The text test
`setup_names_its_publisher_and_copyright_holder` and the device test
`setup_and_the_uninstall_entry_name_the_publisher` hold this.

The uninstall entry also holds a value `Inno Setup: User` with the name
of the Windows account that ran Setup. It is Inno Setup's own value,
written by the engine in every Setup it builds; Garim's script neither
sets nor reads it (seen on Windows 11 ARM64, 2026-12-09).

## What the host says it is

The host's file properties come from a version resource that its build
script writes into the same compiled resource as the icon
(`crates/garim-app/build_version_res.rs`): the company Netwalk Studio,
the file description and product name Garim, the internal name
`garim-app`, the original file name `garim-app.exe`, the copyright line
above, and the file and product versions. Both versions are Garim's
version: as text `x.y.z` (`0.1.0`), as numbers `x.y.z.0`. Setup's own
text file version is `x.y.z.0`; the host's is `x.y.z`. The file
description is the product's name alone because Windows shows it as the
program's name (in Task Manager, for one). The Windows build therefore
needs a version of exactly three numbers: a pre-release suffix fails it.
The test `crates/garim-app/tests/version_resource.rs` holds the writer to
what Microsoft's resource compiler writes, and the device test
`the_installed_host_states_what_it_is` reads the installed file.

The installed filters (`filters\garim-camera-x86.dll` and the native
one) state the same company, product name, copyright line and versions,
with the description "Garim Camera", the camera's name in every
application's list, and their own file names as internal and original
names. Their build compiles `src/garim-camera.rc.in`
(`platform/windows/README.md`); the device test
`the_installed_filters_state_what_they_are` reads the installed files.

## Release builds

The release workflow (`.github/workflows/release.yml`) builds the x64
setup program in its job `windows-setup`, runs the installer's tests on it
(the same tests as CI's, without the compile-only step) and uploads the
very file the tests installed, upgraded and removed, with its `.sha256`,
as the artifact `archive-windows-x64`: a workflow artifact of every run,
on a tag's push and on a manual run alike. The tests record the release
Setup's SHA-256 right after they build it (`release-built.sha256`, beside
`release\`), and the job's next step refuses a Setup whose hash differs
from that record, writes the `.sha256` and hands the hash on as the job's
output. On a tag's push the workflow's `attach` job compares the
downloaded Setup with that output and attaches the Setup and its `.sha256`
to the draft release with the macOS files; the hash is also the input
`setup_x64_sha256` of `sign-update.yml`, which puts the Setup into the
signed update manifest (`docs/release.md`; ADR-0003's amendment of
2026-12-09). The ARM64 setup program is not released and not built by this
workflow: CI's `installer` job builds and tests it on `windows-11-arm`,
and `docs/release.md` says how that job's result is read before a tag.
The Setup is an unsigned build of whatever commit the run was started on.

The setup programs are not Authenticode-signed.

What a release's draft holds, and how it is checked before it is
published, is in `docs/release.md`.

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
| 1 | Not this machine: the other architecture, or a Windows older than build 19044 (x64: Windows 10 21H2, the build of Windows 10 Enterprise LTSC 2021) or 22000 (arm64: Windows 11). Inno Setup refuses such a machine before Garim's code runs, with one message for both causes; each Setup puts in its place Garim's sentence naming the processor and the Windows it needs (`installer-needs-x64`, `installer-needs-arm64`), shown in a box or, with `/SUPPRESSMSGBOXES`, written to the log that `/LOG` names. `-Only Compile` runs the other architecture's Setup in each of Setup's languages and checks that sentence in its log. Also a second Setup started while one is running, in a silent run (below). |
| 7 | Refused; nothing was changed. The log has one line `garim-refusal: <token>`: `close-applications` (the command line asks Setup to close programs: `/CLOSEAPPLICATIONS`, `/FORCECLOSEAPPLICATIONS`, or a `/LOADINF=` file whose `[Setup]` section sets `CloseApplications` or `ForceCloseApplications`, which turns closing on), `dir` (a directory other than `C:\Program Files\Garim` was given), `acl` (that directory, or a directory under it, exists and someone other than an administrator could have made it, grants anyone but administrators more than read and execute, cannot be listed or read, or is a junction or a link; or Program Files itself grants others more than read and execute or has another owner), `runtime-missing` (Microsoft's Visual C++ runtime is missing or older than ONNX Runtime needs; a silent run never downloads it, below), `downgrade` (a newer Garim is installed), `in-use` (a running program holds Garim or one of its filters, below). In an update started by Garim (below) also `update-arguments`, `host-not-asked` and `host-stayed`; there a refusal that comes after Garim's event was set (`host-stayed`, or `in-use` from the last probe) comes after Garim was asked to close, which is the one change such a refusal makes, and Setup then starts Garim again with `failed`, `in-use` or `held-by-garim`. Cancel on the Preparing page of a refused run in a window ends Setup with 7 too. |
| 2 | In a run with a window, the user left the page that says what Setup does (below) with Cancel, also after Back from a refused Preparing page, or the runtime page (below), before a press, after a failed press or after a successful one: Inno Setup's code for "The user clicked Cancel in the wizard before the actual installation started" (its help, "Setup Exit Codes"). Nothing of Garim's was installed; Microsoft's runtime, if the button installed it, stays. Cancel on the Preparing page of a refusal gives 7, above. |
| 5 or 4 | Failed during installation and rolled back. A registration that reports success but writes nothing logs `garim-readback`. In an update started by Garim this comes after Garim was asked to close, and Garim is started again with `failed`. |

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

## The page that says what Setup does

A run with a window first shows one page, before anything is installed:
what Setup installs and where (its own folder under Program Files and a
Start-menu entry, for every user), the camera it registers for every user
(Garim Camera), how to remove all of it (Windows' list of installed apps;
the folder with the user's settings is kept), that with automatic
updates on (the default) a running Garim asks GitHub for a newer version
shortly after it starts and about once a day, fetches one it finds and
starts its Setup after saying so in its window, with Windows asking the
user to allow it, that those requests carry nothing about the user or the
computer beyond what any request carries (GitHub sees the network
address, and a download shows that the copy is not the newest), how to
switch all of it off, and the address of Garim's privacy
statement (`docs/privacy.md` on GitHub). The sentences are
`installer-does-*` in `i18n/<language>/installer.ftl`; the address is the
script's `PrivacyAddress`, shown as text that can be selected and copied.
Setup opens no address. The text sits in one read-only box that wraps and
scrolls, so a longer language loses nothing. The page's button says
Install, or Next when the runtime page (below) follows it. A silent run
(`/SILENT`, `/VERYSILENT`), and so an update started by Garim, shows no
page. A test build logs `garim-test-does-page: <language> <length>`, the
length of the page's text, also in a silent run; CI holds it to each
language's sentences.

After a refusal in a run with a window, the Preparing page has Back as
well as Cancel: Back returns to this page (or to the runtime page), and
Install then checks everything again; a refusal that the command line
decides (`close-applications`, a given directory) comes back the same.
Cancel on the Preparing page ends Setup with 7; Cancel after Back ends it
with 2, Inno Setup's code for a run cancelled before the installation,
because Inno Setup gives 7 only while the Preparing page is the current
page (`Setup.MainForm.pas` L441-446 at tag is-6_7_1). Runs with the
runtime page behaved so already. A silent run has no Back and is not
affected.

Run by hand on a test machine with the runtime present, before a
release: the page in English, Korean and German (first page, button Install,
no Back, the text wrapped, nothing selected and nothing cut, at 100 % and
150 % scaling (at 150 % on a screen at least 850 pixels high: below),
and again with Windows in dark mode, the text readable on
its background), and Install installing; with the runtime missing, the
page saying Next, the runtime page following with Back and Install, Back
returning to the page, and Back, Next and Cancel off during a pressed
download and Microsoft's installer; a refusal (Garim Camera held by a
browser) showing its sentence and Back, then Back, the browser closed and
Install installing; a windowed upgrade over an installed Garim showing
the page again; `/SILENT` and `/VERYSILENT` showing no page.

A limit of the window's size (issue #1144). The window is as large as
Inno Setup makes it by default under the modern style (`WizardSizePercent`
120,120), and Inno Setup does not fit a window to the screen. At 150 %
scaling the window is 1016x776 pixels, so the screen must be at least 850
pixels high for Setup's buttons to show (the window and the taskbar). On
a screen 768 pixels high (1366x768 or 1024x768) at 150 % the window is
taller than the screen and the buttons are under the taskbar: Enter
installs and Esc cancels. At 125 % (814x623) and at 100 % (612x471) the
buttons show. A lower window would take its height from this page's box
and put the privacy statement's address under the box's edge in every
language.

How full the box is. It holds 20 lines at 100 %, 125 % and 150 % scaling
(305, 408 and 511 pixels of lines 15, 20 and 25 pixels high), and the
page opens with the address in view only while the text is no longer
than that. The lines of each language's text, counted in Setup on a
Windows 11 Arm64 guest on 2027-01-02 by asking the box for its line
count (a dash: not counted):

| Language | 100 % | 125 % | 150 % |
| --- | --- | --- | --- |
| `en` | 19 | 17 | 17 |
| `ko` | 19 | - | - |
| `de` | 20 | 19 | 19 |
| `fr` | 20 | 19 | - |
| `es` | 20 | 19 | 19 |
| `pt-BR` | 19 | - | - |
| `pl` | 20 | 20 | 19 |
| `tr` | 18 | 19 | - |
| `ru` | 20 | 20 | 19 |

Turkish at 100 % was counted from a picture. Japanese and Ukrainian were
seen to fit at 100 % in pictures and not counted. Five languages fill the
box to its last line at 100 %, with 4 pixels to spare, and two at 125 %,
with 7. No test counts lines: CI holds the text's length only. So after a
change to an `installer-does-*` sentence, and for a new language, the
page is counted again at the three scalings: one line more in a 20-line
language puts the address under the edge.

## Languages

Setup speaks a language when two things hold: `i18n/` has a directory for
it with an `installer.ftl`, and the installed Inno Setup ships its own
official file for it, so that Setup's buttons and its own messages are in
the same language as Garim's sentences. `scripts/installer_messages.ps1`
generates Setup's `[Languages]` entries from the directories, and
`garim.iss` names no language itself. The generator holds two tables. The
first, `$InstallerLanguages`, maps each tag Setup offers to the name Setup
knows it by and Inno Setup's file: `en` (`Default.isl`, always first), `ko`,
`de`, `fr`, `es`, `pt-BR` (named `ptBR`, since a name may not hold a
hyphen), `pl`, `tr`, `ru`, `uk` and `ja`. The second, `$EnglishInSetup`,
holds the tags the app speaks but Inno Setup 6.7 ships no official file
for: `id`, `vi`, `hi`, `zh-Hans` and `zh-Hant`. Setup is English for those
(the files that exist for them are unofficial ones, which Inno Setup's own
installer does not install). Their `installer.ftl` is still read and held
to every rule, though nothing of it reaches Setup.

Which language a run takes is Inno Setup's rule: a `/LANG=<name>` that
names an entry (`/LANG=ptBR`, not `pt-BR`); else the entry whose language
is exactly Windows' display language; else the first entry of the same
primary language (German for de-AT, French for fr-CA, Spanish for es-MX,
and Brazilian Portuguese for pt-PT, as the app does); else English.
`UsePreviousLanguage=no`: Setup shows no language dialog, so the language
Inno Setup stores at an install is an older detection, not the user's
choice, and every run, an update started by Garim included, follows
Windows' language as it is then. The full device run holds this with an
install under `/LANG=ko` followed by a run without `/LANG=`.

The build stops, naming what to do, in three cases. A directory under
`i18n/` in neither table: add its tag to one of them (to
`$InstallerLanguages` only when the installed Inno Setup ships its file).
An offered language whose file the installed Inno Setup lacks: the
directory the generator was given must be the one that holds `ISCC.exe`
and `Default.isl`, and that Inno Setup must ship the file. A file for a language of `$EnglishInSetup` in Inno Setup's
`Languages` folder: if Inno Setup now ships it, move the tag to
`$InstallerLanguages` and have the buttons quoted in that language's
`installer.ftl` and in `crates/garim-app/src/i18n.rs` corrected, since they
quote the English Setup; if the file is a copy someone put there, remove
it. `package.ps1 -NoCompile`, which needs no Inno Setup, only checks the
sentences.

Two messages of Inno Setup's own are changed per language in the
generated `[Messages]` lines. `WindowsVersionNotSupported` is replaced
whole by `installer-needs-x64` or `installer-needs-arm64` (above, "Running
Setup without a window", exit code 1). The box shown when a filter's
registration fails has two paragraphs: Inno Setup's own
`ErrorRegSvr32Failed` text in that language, with the exit code, read by
the generator from the installed Inno Setup's file, then a blank line and
`installer-registration-failed`. Each keeps its own punctuation, and
nothing of Inno Setup's translations is copied into the repository.

Every language Setup newly offers (a directory arriving under `i18n/`
whose tag is in `$InstallerLanguages`) gets a run by hand in the Windows
test machine, reported with the change that adds it: the page in that
language (nothing cut; it fits or scrolls), the buttons, and one refusal.

## Microsoft's C++ runtime: the button

When Microsoft's Visual C++ runtime is missing or too old, and nothing
else would refuse the run (a command line that asks to close programs, a
given directory, a directory with foreign rules, a newer Garim installed),
a Setup run with a window shows a page of its own before anything is
installed, after the page that says what Setup does: the sentence that the runtime is missing, Microsoft's address
(`https://aka.ms/vc14/vc_redist.x64.exe` or `.arm64.exe`, as text), a
button "Download and install" with a sentence that this is Microsoft's
software under Microsoft's terms, and a status line. Its Back returns to
the page before it. The page's Install
button goes on only when the runtime check passes; until then it says to
use the button or the address, or, after a failed press, the address
alone. A press after the runtime has appeared (installed by hand while
the page was open) says so and downloads nothing. Whether a program holds
Garim's files is not asked before the page: that refusal can still come
at the install. `PrepareToInstall` checks everything again in every run,
so no run installs Garim without the runtime.

**A silent run never downloads.** `/SILENT` and `/VERYSILENT` never show
the page and refuse with `runtime-missing` (exit 7) as before. Install
Microsoft's package yourself, then run Setup again.

**What Setup contacts, and when.** Nothing until the user presses the
button. Then, in the words the maintainer approved (ADR-0010, amendment
of 2026-12-08): "Setup sends one HTTPS request to the address shown and
follows Microsoft's redirect; Windows' proxy settings apply, which may
include looking up a proxy script on the local network; certificate
checks may contact the certificate issuers' servers; Microsoft's
installer and Windows' own protections act as for any download."
Measured on Windows 11 ARM64 (build 26300): `aka.ms` (two redirects) and
`download.visualstudio.microsoft.com`, both on port 443, and nothing else.
On the same machine, on 2026-12-08, the button of a release Setup was
pressed by hand: the press through to Setup going on; Microsoft's window
cancelled (exit 1602) and a second press; a blocked download; and a close
sent to Setup's window while Microsoft's installer ran, which did nothing
and was not acted on later. Setup's process contacted `aka.ms` and
`download.visualstudio.microsoft.com` on port 443 and nothing else, and
nothing at the second press.
Inno Setup sends one GET for the address and follows its redirects; it
asks for no size or date first. The request carries nothing of the
user's: the user agent is Inno Setup's constant `Inno Setup 6.7.1`, which
a script cannot change, and the script adds no header and no credentials.
The download runs on Inno Setup's own download page, whose Stop button
ends it. The downloaded file stays in Setup's own temporary directory
until Setup ends; a Setup that is killed leaves it there, in Inno Setup's
`is-*.tmp` directory in the user's Temp. The signature check is asked to
make no network contact (no revocation check, and retrieval from the
local cache only, the two settings Microsoft documents for that); that
it makes none was not measured with an emptied cache.

**What is run, and from where.** The file is never checked or run where
it was downloaded (Setup's temporary directory lies in the user's own
Temp). Setup opens it once, sharing reading only, and refuses it unless it
is a regular file on a disk with one link, no larger than 64 MB, at the
path it was downloaded to (a Temp on a drive made with `subst` gives
another path, so the copy is refused there and the page falls back to the
address); then it creates
`C:\Program Files\Garim Setup <16 random hex digits>`, checks that
directory as it checks `C:\Program Files\Garim`, and copies the file into
it through that one open handle. Only administrators can write there. The
copy is run only if it is Microsoft's Visual C++ redistributable by all
four tests:

1. its Authenticode signature verifies (`WinVerifyTrust`), with no
   revocation check and no network retrieval;
2. the signer's chain ends in Microsoft's application root "Microsoft Root
   Certificate Authority 2011" (Windows' Microsoft-root chain policy with
   its application-root flag; Microsoft's test roots are never accepted);
3. the signer's display name is exactly `Microsoft Corporation` (no
   issuer is pinned: a shipped Setup cannot follow Microsoft's renewals);
4. its version resource names the redistributable of this Setup's
   architecture: the product name begins with `Microsoft Visual C++ ` and
   holds ` Redistributable (x64)` or ` Redistributable (Arm64)` (case
   ignored), and the file version is at least the runtime Garim needs.

If Microsoft ever signs its package differently, the tests fail closed:
the file is deleted, not run, and the page says to install the runtime
from the address. Setup then starts the copy as
`vc_redist.exe /install /passive /norestart` in that directory:
Microsoft's own progress window, asking nothing, never restarting. While
it runs, the page's Install, Back and Cancel buttons are disabled and the
window's close box does nothing (measured: a close sent then did nothing
and was not acted on later). For up to about three seconds after
Microsoft's installer has ended, while Setup retries the removal of the
run directory, Setup does not read its window's messages; a click on
Cancel or the close box in that time may be acted on once the page is
usable again, with Inno Setup's own question whether to exit (measured on
Windows 11 ARM64, 2026-12-09: a Cancel click posted 60 ms after
Microsoft's installer exited was acted on 0.2 s later, when the removal
had succeeded, with that question; answering No returns to the page).
What Microsoft's installer does next (it
copies itself under `C:\Windows\Temp` and runs from there) is
Microsoft's program acting.

What this claims and no more (ADR-0027): the file Setup runs was verified
where the signed-in user cannot write; it does not claim that an elevated
Setup is safe against every program of the same user (Inno Setup itself
starts from the user's Temp).

**After Microsoft's installer** (its exit codes are Windows Installer's)
Setup checks the runtime again, and goes on only if that check passes,
whatever the code: a failure code with the runtime present goes on (with
Install), and a success code without it does not.

| Exit code | The page says |
| --- | --- |
| any code but 3010 and 1641, with the runtime check passing | The runtime is installed; press Install. |
| 3010 (a restart is needed) or 1641, with the runtime check passing | The same, and restart Windows before you open Garim. Setup restarts nothing. |
| 1618 (another installation is running) or 1602 (Microsoft's window was closed), with the runtime check failing | Wait and press the button again: the same verified copy is run again, with no second download. |
| any other, with the runtime check failing | The automatic way did not work: install the runtime from the address, then press Install. The button stays off. Install still goes on if the runtime is there by then. |

Any failure (offline, a proxy, a file that is not Microsoft's, a non-zero
exit) leaves the page as it was, with the address and a line saying so.
Nothing of Garim's is installed then. What Microsoft's installer did, it
did: it writes its own log, and an exit that asks for a restart has
already changed the system. The uninstaller leaves Microsoft's runtime;
Windows' Installed apps removes it.

**The run directory.** It is removed when Microsoft's installer has
ended (kept only after 1618 or 1602, for the next press); if the file is
still held at that moment, as it was for a moment after the installer's
exit in two runs of four on Windows 11 ARM64, a moment later (Setup tries
again for about three seconds, 13 tries, the count Inno Setup itself uses
for a file in use, while the page still says Microsoft's installer is
running; in the runs measured the second removal succeeded 0.25 to 0.6 s
after the exit), and otherwise at the latest when Setup goes
on or ends, Cancel and the close box included. A removal that succeeds
after one that failed logs `garim-runtime-copy: the run directory is
removed`. A removal that fails (another program holds the file open:
users may read it) is tried again, at the latest when Setup ends; then Setup tries
deleting the file a few more times over about three seconds, and if the
file is still held it marks the file and the directory for deletion at
the next restart of Windows (as Inno Setup's uninstaller does with a file
in use) and logs that. So the directory stays only when Setup is killed,
or when another program holds the file open as Setup ends (then until the
next restart, or until it is removed by hand):
`C:\Program Files\Garim Setup ` followed by 16 hex digits, holding
Microsoft's package, readable and not changeable by users. No later Setup
and no uninstaller looks for it (Inno Setup's own run directory in the
user's Temp is not swept by a later Setup either; that one Windows'
clean-up can clear, this one it cannot). Remove it by hand, from an
elevated prompt, when no Setup is running:
`rmdir /s "C:\Program Files\Garim Setup <digits>"`.

**The log** (only with `/LOG`): `garim-runtime-download: ok | failed`,
`garim-runtime-copy: ok | failed (...)`, `garim-runtime-signature: ok |
invalid (...) | not-microsoft (...)`, `garim-runtime-identity: ok |
not-the-redistributable (...)`, `garim-runtime-install: exit <n>`. They
name no user, path or address: Garim's own lines for the button carry
fixed text, codes and versions. In a run started with `/LOG`, Inno Setup's
own lines name the address and the download's path under its temporary
directory, which lies in the user's Temp and so holds the user's name, as
its "Created temporary directory" line does in every logged run.

**Tests.** No CI test presses the button: a silent run never shows the
page, and the hosted runners cannot drive an elevated Setup's window. CI
runs the test build with its `VerifyOnly` value, which makes Setup copy a
file into a run directory and apply the same four tests to it, then end
without starting it: an unsigned program and Inno Setup's compiler
(another publisher) are refused; a Microsoft redistributable already on
the runner (under `C:\ProgramData\Package Cache`) is accepted when one is
there, is refused for its signer's name when the test build's
`ExpectedSigner` value names someone else (that value changes only the
name compared, never the root), and one of another architecture is
refused; a hard link, an empty file, a file over 64 MB and a symbolic
link are refused before any run directory is made; and a file signed as
"Microsoft Corporation" under a test root is refused for its root. That
last test adds the test root to the machine's trusted roots and removes
it again (a failed removal fails it), and runs only on a runner GitHub
hosts (`GITHUB_ACTIONS` is `true` and `RUNNER_ENVIRONMENT` is
`github-hosted`), which is discarded after the job; never by hand, never on
a self-hosted runner. CI also checks the run directory's rules, `{tmp}`'s
rules (the user may read and execute, nothing more), the page's answer
to each exit code (the test build's `RuntimeInstallerExitCode` stands in
for Microsoft's installer), when the page would be offered (the runtime
missing alone: yes; with a newer Garim installed or a refused directory:
no), and that a run with `/VERYSILENT` or `/SILENT` and the download
pointed at a local listener never connects.
Run by hand on a test machine without the runtime, before a release: the
press, the download, Microsoft's installer, Setup going on; offline; a
standard user elevating with an administrator's credentials; Install, Back
and the close box dead while Microsoft's installer runs; a second press after
1602 and after 1618; a failed press leaving the page usable; a planted or
hard-linked file at the download path refused and the run directory gone
afterwards; the run directory's file held open by another program as
Setup ends, then gone after a restart; the run directory's rules under an
elevation through the UAC
prompt; whether a fresh Windows holds "Microsoft Root Certificate
Authority 2011" in its root store.

**Microsoft's current package.** The address is a permalink: Microsoft
serves whatever version is current there, and changes it without notice.
The rows above apply the rule only to a package the runner already holds
(none on the ARM runner), so they cannot see what Setup would do with the
package a user's press fetches today. Two modes of the test script are
for a run that downloads it:

```powershell
scripts/tests/installer.tests.ps1 -Arch x64 -Only RuntimeAddress
scripts/tests/installer.tests.ps1 -Arch x64 -Only RuntimeRule -RuntimePackage <file> [-OnnxRuntime <dir>]
```

`-Only RuntimeAddress` prints one line, `garim-runtime-address: <address>`,
the address `garim.iss` names for the architecture (read from the
`#if Arch == "arm64"` block; any other shape of that block is an error).
`-Only RuntimeRule` compiles a test Setup from stand-in files and applies
Setup's own rule to the file: the rule must accept it (`garim-runtime-copy`,
`-signature` and `-identity` all `ok`), and, run again with the test
build's `ExpectedSigner` naming someone else, must refuse it by the
signer's name, which shows the name comparison at work on that very file.
It prints the rule's lines, the signer's name, the file version, the
product name, the size and the SHA-256, and exits 0 when both hold, 1
otherwise. The runtime minimum compiled in is ONNX Runtime's
(`-OnnxRuntime` or `GARIM_INSTALLER_ORT_DIR`), as in the shipped Setup;
without it the mode says so and uses 14.40, and then cannot see an ONNX
Runtime built with a toolset newer than Microsoft's current package. The
two modes are for a run that downloads the package Microsoft serves at
that address and applies Setup's rule to it: a refusal there means Setup
would refuse Microsoft's own download for a user without the runtime (a
new signer's name, product name, size or packaging). That run is
`.github/workflows/runtime-rule.yml`, on the x64 and the ARM64 runner:
every Monday, by hand, and on a pull request that touches
`platform/windows/installer/`, `platform/windows/scripts/`, ONNX Runtime's
fetch script or the workflow itself. It reads the
address with `-Only RuntimeAddress`, downloads it, and runs
`-Only RuntimeRule` on the file with ONNX Runtime fetched; it gates
nothing, and what a red run means is in `docs/release.md`, "The weekly
runtime-rule check". The script's full run (without `-Only`) starts
`-Only RuntimeAddress` on each runner it runs on and requires its one
line; it
starts `-Only RuntimeRule` once on the cached package, and requires the
rule's lines from both of its runs, so that mode's compile and its whole
path run in every run of the installer tests on the x64 runner, when its
image holds a cached package of this architecture (the ARM runner has none
and skips that row). CI runs these scripts under PowerShell 7; they are
written for Windows PowerShell 5.1 as well, which CI does not run.
`-Only RuntimeRule` needs an elevated shell, Inno Setup, and a test machine
with no Garim installed: it refuses a machine with Garim and never removes
it. It starts only the test Setup, which installs nothing; the package
itself is never started. It removes `HKLM\SOFTWARE\GarimTest` before,
between and after its two runs. Its work directory, `-OutDir`, keeps the
test build of Setup made from stand-in files (`runtime-rule`) and Setup's
logs (`logs`, which hold local paths) until it is removed; and if Setup is
killed at its time limit, its run directory `Garim Setup <16 hex digits>`
in Program Files (a copy of the package) may stay.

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
Setup closes no program, ever. In an update started by Garim (below)
Setup sets the one event that Garim made and passed to it, and Garim
closes itself; Setup still closes nothing. A command line that asks Inno Setup to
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
Nothing is sent and nothing is kept.

Setup tells Garim from another program by the path of the holder's
process, not by the name Windows gives it, which follows the program's
description and language. It opens the process with the least access
that reads the path, and compares the path with the installed host's;
the path is never shown or logged. A process it cannot open or read is
treated as any other program: it is named, or the general sentence is
shown. The refusal itself never depends on this. Garim is recognised
when the path Windows reports for the holder's process equals the
installed host's path (ASCII case ignored); a copy of the same name
running from elsewhere is not. What Windows reports for a Garim started
through a short (8.3) path or through a link to its folder is not
measured; where it differs, Garim is named like any other program. The
device test `the_real_host_holding_is_recognised_as_garim` shows that the
installed host is recognised, and
`a_same_named_program_elsewhere_is_not_garim` that a program of the same
name elsewhere is not; `a_holder_whose_process_cannot_be_opened_is_named`
and `a_live_holder_that_is_not_garim_is_named` show that a holder whose
process has ended, and a running program that is not Garim, are named.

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

In a window the refusal is the Preparing page with Back and Cancel:
close the programs, then Back and Install check again (above, "The page
that says what Setup does"), or run Setup again. The
uninstaller shows the sentence in a message box when it runs with a
window (from Windows' Installed apps); a silent uninstall (`/SILENT` or
`/VERYSILENT`, as Windows' quiet uninstall runs it) shows nothing, logs
and exits with 1.

## An update started by Garim

A running Garim installs a newer version by starting the downloaded Setup
itself (ADR-0029), with two switches of Garim's own after the quiet ones:

```powershell
garim-<version>-windows-<arch>-setup.exe /SILENT /SUPPRESSMSGBOXES /NORESTART /GARIMUPDATE=<event name> /GARIMHOST=<process id>
```

`/GARIMUPDATE=` names an event Garim made for this update,
`Local\me.netwalk.garim.update-` followed by exactly 32 lowercase
hexadecimal digits (ADR-0010); `/GARIMHOST=` is Garim's process id in
decimal. Setup takes this update mode only when one of the two switches
has a value, the run is silent (`/SILENT` or `/VERYSILENT`),
`/SUPPRESSMSGBOXES` is given, and Setup has a non-elevated first process:
Inno Setup, started by a program that is not elevated, starts itself
again elevated and tells that instance so with its own parameter
`/SPAWNWND=`, which the script reads. A Setup started already elevated
(by a Garim started "as administrator", on a machine with account control
off, or by the built-in Administrator) has no such process; it ignores
the two switches and is the Setup a person starts, which refuses `in-use`
while Garim runs. Outside the mode the switches mean nothing.

In the mode Setup, in this order:

1. refuses as every run does, the mode's arguments checked right after
   `close-applications`: both switches given, the name of the form above,
   the id 1 to 10 digits whose value is 1 to 4294967295; anything else is
   `update-arguments`. Then `dir`, `acl`, `runtime-missing` and
   `downgrade`, none of which needs a file to be free;
2. probes the two filters (not Garim's own file): held means `in-use`
   at once, with no holders' line; Garim keeps running and tells the user;
3. asks Windows for the session of the process the id names, and opens
   it only when that is Setup's own session; then checks that its
   program is the installed host (`C:\Program Files\Garim\garim-app.exe`,
   the comparison that recognises Garim as a holder), opens Garim's event
   for setting it alone, sets it, and waits up to 30 seconds for that
   process to end. Garim closes itself when its event is set; Setup closes
   no program. An id that names no process, or a process that has ended,
   is taken for a Garim that has gone: nothing is asked, and nothing will
   be started at the end. A process of another session, a live program
   that is not the installed host, or an event or process that cannot be
   opened while Garim lives, is `host-not-asked`, before anything is set;
   a Garim that has not ended within the bound is `host-stayed`;
4. probes all three files as every run does (`in-use`, with the holders'
   line), and installs.

The mode's own refusals (`update-arguments`, the early `in-use`,
`host-not-asked`, `host-stayed`) are shown to nobody: Inno Setup logs
`PrepareToInstall failed: garim-update: <token>` and the usual
`garim-refusal: <token>` line, when a log was asked for.

When Setup has set Garim's event, it starts Garim again at its end:
`C:\Program Files\Garim\garim-app.exe --update-outcome=<token>`, in
that directory, through Inno Setup's non-elevated first process (Inno
Setup's `ExecAsOriginalUser`), so at the level of whoever started Setup
and never elevated by it. Measured on Windows 11 ARM64 (2026-12-21) with
a small Inno Setup script written for the measurement, started by a
non-elevated desktop process of an administrator account with approval
set to no prompt, calling `ExecAsOriginalUser` from `DeinitializeSetup`
after an install and after a refusal: the program ran at medium
integrity, as the same user. The token is `installed` when the install
step completed; `held-by-garim` when the last probe refused and Garim's
own process is among the holders it found in the user's session
(`garim-holders: garim`: a capture process that has not ended, or a
Garim a reader started meanwhile; ADR-0029's amendment of 2026-12-29;
Garim is looked for before any other name, and another program may hold
a file too); `in-use` when the last probe refused without Garim among
them; and `failed` for anything else: Garim did not end within the
bound (Garim's side is to exit quietly when it finds its own instance
still running, ADR-0029; that side is not part of Setup), the copy or
the registration failed (exit 5 or 4), or the user pressed Cancel on
the progress window of a `/SILENT` run (exit 2 or 5). When the event
was not set (a refusal before it, a Garim that had gone, or outside the
mode) nothing is started. A start that fails or raises starts nothing and
logs `garim-update: start-failed`. No log line of the mode names a
process id or a path. In the state `held-by-garim` reports, the
uninstaller and a Setup run by hand name Garim as the holder too, and
their sentence's advice (quit Garim from its tray icon) cannot be
followed when only a capture process is left, which has no tray icon
(ADR-0029's amendment records it).

With Windows 11's Administrator protection on, the mode works, because
Garim's event grants the user's log-on session full access and the token
of the account the system makes for the elevation carries that log-on
session. Measured on Windows 11 ARM64 (2026-12-22): Windows asks for
consent (Allow changes or Don't allow; that policy has no setting without
a prompt), the elevated Setup runs as the system-made account, Garim ends
on its event, the newer version is installed, and Garim is started again
with `installed` at medium integrity as the user who started Setup.

The mode rests on Inno Setup's own `/SPAWNWND=` parameter, which Inno
Setup does not document for scripts: its parse, its spawn client and
`ExecAsOriginalUser` were read at tag `is-6_7_1` and compared in 6.7.2,
6.7.3 and 6.7.4, where they are the same. `garim.iss` therefore refuses
to compile with an Inno Setup above 6.7.4 (`#error`, naming what to
compare); a runner image that moves past 6.7.4 fails the installer jobs
until that code has been read again, the row below run again and the
bound raised.

**Tests.** The device tests start a stand-in for Garim
(`tests/update_stand_in.cpp`, staged as `garim-app.exe` in test builds of
two versions and in one whose registration fails), which makes the event,
prints `ready` and `signalled`, and, started with `--update-outcome=`,
writes what it was started with to a file the test names (the test
value `UpdateRecord`). Started with `--child <milliseconds>`, it also
starts a child from its own file that stands for Garim's capture process
(ADR-0032) and prints `child <pid>` after `ready`: the child stays that
long after its host has ended, or, with `--child-first`, the host ends it
before it ends itself. The test values `FirstProcessIs` (stands in for
`/SPAWNWND=`, which a Setup started from the tests' elevated shell does
not have; Garim is then started in Setup's own process, at high
integrity) and `HostExitBoundMs` (a shorter bound) are read only by test
builds. Run by hand on a logged-on desktop before a release: an update
from a non-elevated desktop process with `/SILENT` and without
`FirstProcessIs`, where the record must say medium integrity and the
desktop user.

What the mode cannot do, or does not know:

- A Setup that is killed or crashes after it set the event: Garim has
  closed, and nothing starts it again or says why.
- Setup's non-elevated first process (it shows as "Setup" among the
  running programs) ended by someone while the elevated one works: the
  install ends as it would, the start fails (`garim-update: start-failed`
  in a log, if one was asked for), and no Garim comes back.
- A first process that is alive and does not answer: the start does not
  return, Setup does not end, and a later Setup is refused (exit 1) until
  that one is ended. From Inno Setup's code, not measured; in the measured
  runs the first process answered every time.
- `failed` after a copy that stopped part-way: the installed Garim may not
  start.
- The user quits Garim while Windows' elevation prompt is up (it can stay
  up for minutes): the event is gone. If Garim's process id has not been
  reused, Setup installs and starts nothing. If it has been reused by a
  live program, Setup refuses `host-not-asked`: nothing installed, no
  word. Which of the two happens is chance; either way no Garim is
  started.
- Garim ends in the instant between Setup's opening of its event and the
  setting of it: the event still exists through Setup's handle, the
  setting succeeds, and Garim is started again with the outcome although
  the user had just quit it.
- A program that opens Garim Camera after the filters' probe and before
  Garim has closed, or during the wait: Garim closes on the signal, a
  meeting shows "Garim is not running", and the last probe refuses
  `in-use`: nothing is installed and Garim comes back with `in-use` (or
  `held-by-garim` when the filter has started Garim again meanwhile and
  the probe finds it among the holders). The filters' probe is the last
  thing before the signal to keep that time short.
- A Setup started already elevated has no mode (above): Garim tells the
  user to run the installer.
- A standard user who approves the prompt with an administrator's
  password is not measured (the run needs a typed password). The
  elevated Setup then runs as that administrator. Garim's event grants
  full access to SYSTEM, to the user and to the user's log-on session
  (measured on Windows 11 ARM64 (2026-12-22), a standard user logged on
  at the desktop). A process started under a batch log-on (a scheduled
  task with a stored password, in session 0) was read too and gets
  another list, in which the log-on session may only read and wait; that
  is another kind of log-on than a desktop user's Garim. So Setup can set
  the event if Windows gives the elevated Setup's token the user's log-on
  session, as it does under Administrator protection (above), and the
  mode then works as for an administrator; if it does not, the event
  cannot be opened and Setup refuses `host-not-asked`: nothing closed,
  nothing installed, no word. Which of the two happens is not known. A
  standard user can always install a new version by running Setup.
- The id of a live program that is not the installed host (a reused id,
  or a caller's mistake): `host-not-asked` at once, nothing waited for. A
  Garim started through a short (8.3) path or a link to its folder may be
  reported by Windows under another spelling (not measured) and is then
  refused the same way.
- When Windows cannot tell the session of the process the id names,
  Setup takes it for a Garim that has gone and asks nothing; if it still
  runs, the last probe finds its file held and refuses `in-use`, as for a
  Setup a person started.
- Exit codes other than 7 that reach Garim: 1 for a standard user on a
  machine with account control off (Setup cannot elevate), for a second
  Setup while one waits at the prompt, and for a refused prompt (1
  measured when the consent program ended; 2 by Inno Setup's source for
  "No").
- While Setup waits for Garim to end (up to 30 seconds), the progress
  window of a `/SILENT` run does not repaint or answer. Measured on
  Windows 11 ARM64 (2026-12-21): Windows counted the window as hung after
  5 to 9 seconds and showed no "(Not Responding)" title or ghost window,
  also with clicks sent to it; a person's click or drag in that time is
  not measured. If someone ends Setup then, it is the first limit above:
  Garim has closed, and nothing starts it again.
- Garim must not start Setup inside a job that ends its processes when
  Garim exits: Setup's first process has to outlive Garim to start it
  again.

## What Setup deletes

Every delete in Setup, its uninstaller and the tests, and what its path is
built from:

| Where | What it deletes | The path is built from | Can a caller choose it? |
| --- | --- | --- | --- |
| `DeleteCameraKeys`, called by `RemoveCameraKeys` (the uninstaller, after its removal) and `RemoveOwnCameraKeys` (Setup's end, after a first install that reached the copy and did not finish) | Garim Camera's class key and category entry with their subkeys (`RegDeleteKeyIncludingSubkeys`), in each registry view | The script's own class id and two constant prefixes | No: the id is a literal, and the procedure refuses one that is not a class id (below) |
| The filters' `DllUnregisterServer` (Inno Setup runs `regsvr32 /u` on uninstall and on rollback) | `CLSID\<id>` with its subkeys (`RegDeleteTreeW`, `src/registration.cpp`) | `GARIM_CAMERA_CLSID_TEXT` in the generated `src/garim_transport.h` | No; `src/identity.h` asserts its length at compile time |
| `RemoveRunDir` | The runtime button's run directory (`DelTree`) | `{commonpf64}`, `\Garim Setup ` and 16 random hexadecimal digits, set only once `CreateDirectoryW` has made it; nothing when it is empty | No |
| `RemoveRunDirAfterInstaller`, `RemoveRunDirAtEnd` | One file, and the empty directory at the next restart (`DelayDeleteFile`, `RestartReplace`) | The run directory and a constant file name | No |
| `[UninstallDelete]` | `{app}\*.tmp` and `{app}\filters\*.tmp`, files only | `{app}`, which Setup fixes (the `dir` refusal) and writes into the uninstall log at install time; the uninstaller's code and data come from `unins000.dat` in the directory only administrators can change | No |
| Inno Setup's own uninstall | The uninstall entry (`..._is1`), the Start-menu entry, the installed files | The literal `AppGuid`, `[Icons]`, `[Files]` | No |
| The tests | `Remove-Key` (`scripts/tests/installer.tests.ps1`), `tests/registration_test.cpp`'s `test-<pid>` key, `tests/host_start_test.cpp`'s `TestKey` (the one key it made, without subkeys: `RegDeleteKeyExW`), `delete_class_tree` in `garim-vcam`'s Windows tests | The tests' own names | `Remove-Key` refuses a path that `Test-DeletableKeyPath` does not allow (empty, an empty segment, or one that ends in `CLSID` or `Instance`), and `delete_class_tree` a name that is not a class id (`deletable_name`); the C++ tests' names are their own constants |

The other inputs of the build (`AppVersion`, `Arch`, `StageDir`,
`MessagesFile`, `RuntimeMinMajor` and `RuntimeMinMinor`) reach no path on
the user's machine. `scripts/check_install.ps1` deletes nothing;
`scripts/register.ps1` deletes nothing itself, and its `-Remove` runs the
filters' `DllUnregisterServer` (the second row).

Garim Camera's class id is a literal in `garim.iss` (`#define Clsid`), a
copy of `GARIM_CAMERA_CLSID_TEXT` in `src/garim_transport.h` (ADR-0021).
The text test `the_class_id_is_a_literal_equal_to_the_header_s`
(`scripts/tests/installer_scripts.tests.ps1`) holds the two equal: case,
braces and digits. It is not an input of the build: a build given `Clsid`
in any form (`/DClsid=` with or without a text, `/DClsid` alone) stops at
the script's `#error`, because the keys above are named by it and a text
from outside could name their parent; an empty one names the class root.
`DeleteCameraKeys`, the one place that deletes a registry key, deletes
nothing unless the id is a class id in its registry form (`IsClassId`: 38
characters, braces around 8-4-4-4-12 hexadecimal digits of either case)
and logs `garim: the class id is not one; no registry key is removed`
instead. A test build reads two values for this under
`HKLM\SOFTWARE\GarimTest`, a release build neither:
`ClassIdCase0`, `ClassIdCase1`, ... make Setup log
`garim-test-classid: <n> yes` or `no` for each and end without installing
or removing anything; `ClassIdIs` stands in for the class id wherever the
keys are read or removed, but only when its text is no class id. A
stand-in that is a class id is ignored, so no value there can name a key
for a test build or its uninstaller to remove, and the removal refuses
every text it does take. The tests set `ClassIdIs` only to `{1234}`, and a
text test holds that.

## Known limits

- Nothing of Garim has been run on Windows 10; the x64 setup program
  allows it from build 19044 on. The runtime button's tests, the
  Microsoft-root policy's application-root flag among them, were measured
  on Windows 11 only; where the flag is not honoured the button falls back
  to the address.
- The runtime button's path (the press, the download, the copy into the
  run directory from the download, Microsoft's installer, the check after
  it) is exercised by hand on a test machine, not in CI (above).
- Signature checks use only what Windows already holds: a machine whose
  root store lacks "Microsoft Root Certificate Authority 2011", or that
  cannot build the chain from its cache, refuses Microsoft's genuine
  package and shows the address.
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
  A silent run has no retry inside it: close the programs and run Setup
  again (in a window, Back and Install check again).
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
- On Windows on ARM the `arm64` runtime key is required, and it is enough
  whichever package wrote it. Measured on Windows 11 ARM64 build 26300
  (2026-12-08, runtime 14.52.37029; one version, one machine): Microsoft's
  x64 package alone installs the same runtime files into System32 as the
  Arm64 package (`vcruntime140.dll`, `msvcp140.dll`, `msvcp140_1.dll`, of
  machine type 0xAA64) and writes the `arm64` key; with only it Setup's
  check passes and the installed ARM64 `onnxruntime.dll` loads; with
  neither package the load fails with error 126. Microsoft's page
  (learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist):
  "The X64 Redistributable package contains both ARM64 and X64 binaries."
- A machine with a newer Garim installed AND no runtime (rare: the newer
  Garim was installed with the runtime, and the runtime was removed since)
  is refused with `runtime-missing` and Microsoft's address, without the
  runtime page, since Setup checks the runtime before the version; once the
  runtime is there, the next run is refused with `downgrade`.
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
- Setup started by a tool that enables the backup privilege (OpenSSH,
  some deployment tools) can list a directory whose listing is denied to
  it, and then checks what is below instead of refusing for the listing.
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
