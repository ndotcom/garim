---
status: "accepted"
date: 2026-12-08
decision-makers: [maintainer (the engine; no Microsoft runtime shipped; unsigned pending the guest rows), coordinator, Windows lane]
consulted: [UI lane (sentences, first run), red teams of the installer's plan and design]
informed: [macOS lane]
---

# The Windows installer is Inno Setup, per machine, registers the camera, and ships no Microsoft runtime

## Context and Problem Statement

Garim on Windows is a host program and two DirectShow filter DLLs (x86 and
the native one, ADR-0009) that other programs load. Until now the release
was a tar.gz; a user could not register the camera without a command line.
0.1.0 needs an installer: which engine, what it writes, what it refuses,
and what it does about Microsoft's C++ runtime, which the official
`onnxruntime.dll` imports.

## Decision Drivers

- Only an administrator may write the directory the filters load from (ADR-0021).
- The host never runs elevated (ADR-0021); nothing leaves the machine (ADR-0010).
- A failed install must not end with exit 0 and no camera; an error never shows a raw frame.
- GPL-compatible tooling present on GitHub's Windows runners, x64 and ARM64.
- No signing certificate yet (ADR-0003).

## Considered Options

1. Inno Setup 6.7.1 (chosen).
2. NSIS (the maintainer's first wish, for looks; then "something prettier?", then "screens first").
3. WiX / MSI.
4. MSIX.
5. A one-window engine (Squirrel, Velopack, Burn) or a window of Garim's own over a silent engine.

## Decision Outcome

Chosen option: "Inno Setup", decided by the maintainer on 2026-12-08
("inno셋업인가 그걸로 바꿔 인스톨러는"), with the wizard cut to progress and
finish. [2026-12-28: a run with a window now begins with one page of
Garim's own that says what Setup does before anything is installed; the
amendment of that day, below.] Decided by the maintainer: the engine, that no Microsoft runtime
is shipped, and (2026-12-08, asked by them) that Setup may fetch
Microsoft's runtime from Microsoft on the user's press (ADR-0010's
amendment of that day). Accepted by the coordinator on 2026-12-08 under
the maintainer's delegation, the rest being the Windows lane's design
after its red teams. Still open, to be amended here when decided:
signing. What the installer does:

- **One setup program per architecture** (x64; ARM64), each with the x86
  filter and its native one. The wrong machine is refused. [0.1.0
  releases the x64 Setup only; the ARM64 Setup is built and tested by
  CI's installer job on pushes to main (a newer push cancels a running
  one; `docs/release.md` says how a cancelled run is read) and not
  released. Entered by
  the coordinator on 2026-12-21; wording to be reviewed by the
  maintainer.]
- **Per machine, elevated, one fixed directory**, `Program Files\Garim`,
  resolved from the registry's 64-bit view and compared before anything is
  written; a `/DIR=` or a `/LOADINF=` directory that differs is refused,
  and so is an existing directory with foreign rules (the section "An
  existing directory with foreign rules" below lists them); no earlier
  directory is remembered.
- **The installer registers Garim Camera**: each filter through the
  `regsvr32` of its bitness, and Setup reads both registry views back
  before the point of no rollback, so a registration that reports success
  and writes nothing fails the install. First run on Windows therefore has
  no driver step.
- **No Microsoft C++ runtime is shipped** (maintainer, 2026-12-08, the
  third of four options). Setup reads Microsoft's documented key
  `HKLM\SOFTWARE\[Wow6432Node\]Microsoft\VisualStudio\14.0\VC\Runtimes\<arch>`
  and requires its `Major`/`Minor` (values Microsoft documents) to be at
  least the linker version in `onnxruntime.dll`'s header, read at packaging
  (14.44 for ONNX Runtime 1.31.0; packaging fails below 14.40, since
  Microsoft does not say the header always holds the newest tools'
  version). `Installed`, a value Microsoft does not document, is not
  read. On ARM64 the `arm64` key is required, whichever package wrote
  it: Microsoft's x64 redistributable also installs the ARM64 runtime on
  an ARM64 device and writes that key ("The X64 Redistributable package
  contains both ARM64 and X64 binaries",
  learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist, read
  2026-12-08; measured for 14.52.37029 on Windows 11 ARM64 build 26300:
  with only the x64 package, the same `System32` runtime files as with
  the ARM64 package, Setup's check passes and the ARM64
  `onnxruntime.dll` loads; with neither package the key is absent and
  the load fails with error 126; one version, one machine). The
  uninstaller never refuses for the runtime.
  When it is missing the first installer says so and shows
  Microsoft's address as text; it opens no connection and starts no
  browser. In a change of its own Setup gains one button that fetches
  Microsoft's package from that address and runs it once Microsoft's
  signature on it has verified, under the conditions of ADR-0010's
  amendment (never in a silent run; any failure falls back to the
  sentence). The host itself links the C runtime statically (#499), so
  only that one library needs the installed runtime.
- **Setup starts no program of Garim's**: an elevated Setup cannot
  reliably start one as the signed-in user. [Changed 2026-12-21: one
  exception, the update a running Garim starts (ADR-0029). Garim starts
  Setup with `/GARIMUPDATE=<event>` and `/GARIMHOST=<its process id>` in
  a silent run with message boxes suppressed. Setup takes that mode only
  when it has a non-elevated first process (Inno Setup started itself
  again elevated and told the elevated instance so by its own parameter;
  a Setup that was started already elevated has no such process and
  ignores the two switches). In the mode Setup first makes every refusal
  that needs nothing free and probes the two filter files, and checks
  that the process id names the installed host; only then it sets the
  named event, at which Garim closes itself, waits up to 30 seconds for
  that process to end, probes all three files and installs. Setup closes
  no program: it sets one event of the Garim that asked. When it has set
  the event, Setup starts `{app}\garim-app.exe
  --update-outcome=<installed|in-use|failed>` at its end through that
  first process, so at the level of whoever started Setup and never in
  the elevated Setup itself: the reason above (an elevated Setup cannot
  reliably start one as the signed-in user) is met by Inno's own
  non-elevated side, measured on 2026-12-21 with a scratch Inno script:
  medium integrity, the same user. A Garim that was started elevated, a
  machine with account control off and the built-in Administrator
  account get no mode and are told to run the installer. A standard user
  who approves the prompt with another account's password cannot update
  this way either (Setup, running as that other account, cannot set
  Garim's event): inferred, not measured. Precedents: Visual Studio Code
  starts Code again from a `postinstall` entry of its Inno script, which
  runs as the original user (`build/win32/code.iss` 126 at 281d13b);
  OBS's and Mozilla's updaters start the program again from their
  non-elevated process (`updater.cpp` 1877-1908 at 8057a2e; `updater.cpp`
  2826-2850 at cc21161); the wait on a handle of a process whose id was
  passed is Squirrel's (`Program.cs` 529 at 51f5e2cb); 30 seconds is the
  Mozilla updater's wait for its parent (`PARENT_WAIT`, `updater.cpp`
  88-91 at 916acd6c) and Restart Manager's allowance (`RmShutdown`).
  (Entered by the coordinator; wording to be reviewed by the
  maintainer.)] A Start-menu entry; the last
  page says to open Garim from there. Setup runs `regsvr32`, and, only
  after the user's press on the page for it, Microsoft's runtime installer
  (ADR-0010's amendment). For that it creates `C:\Program Files\Garim
  Setup <16 random hex digits>` (only administrators write there; checked
  by the same rules as Program Files), copies the downloaded file into it
  through an open, checked handle (a regular disk file, one hard link, at
  most 64 MB, the size read), verifies and runs it there, and removes the
  directory when Microsoft's installer has ended; if the file is still
  held at that moment (seen in two runs of four on the test machine) it
  tries again for about a second, then when Setup goes on, and when
  Setup ends. Only after Microsoft's installer reported that another
  installation was running or that the user cancelled it does the
  verified copy stay for one more press, which makes no second request. A Setup that is KILLED in
  between, or a program that holds the file open when Setup ends, leaves
  that directory (Microsoft's package, readable and not changeable by
  users): in the second case Setup marks the file and then the directory
  for deletion at the next restart, as Inno Setup's uninstaller does for
  a file in use (`RestartReplace`; this last step is read against the
  engine's source and not exercised by a test); no later Setup sweeps
  it, and the README says to remove it by hand. A user's program can also make the press fail by holding
  the file open while it is verified: a refusal, not a wrong file run. Inno Setup's own run directory `is-<random>.tmp` is
  likewise never swept by a later Setup (`jrsoftware/issrc` at
  `is-6_7_1`, `Projects/Src/SetupLdrAndSetup.InstFunc.pas` L176, read by
  the Windows lane); the difference: Inno's lies in the user's Temp, which
  Windows' clean-up clears, and this one in Program Files. What this
  claims and no more: the file Setup RUNS was verified where the
  signed-in user cannot write; it does not claim that an elevated Setup
  is safe against every program of the same user (Inno Setup itself
  starts from the user's Temp).
- **In use: refuse, name, never close.** Setup and the uninstaller probe
  the host and each filter with an open for write that shares everything,
  the probe Chromium's installer uses (`chromium/chromium`,
  `chrome/installer/util/conditional_work_item.cc` at 5478b1c4, L57-85:
  `FILE_WRITE_DATA` with read, write and delete shared; "A running
  executable is open with exclusive write access, so attempting to write
  to it will fail with a sharing violation"). Chromium probes once and
  counts every failure to open as in use; Garim counts only a sharing
  violation, and retries for about four seconds, as Inno Setup itself
  retries a file in use at the copy (`jrsoftware/issrc` at `is-6_7_1`,
  `Projects/Src/Setup.Install.pas` L505-528 and
  `PerformFileOperationWithRetries(4, ...)` at L1170 and L1204: four
  retries a second apart). An exclusive open would refuse on any passing
  reader (a scanner, the indexer, Explorer). Measured on Windows 11 ARM64 (build 26300, Defender
  on, 2026-12-08): every loaded image refused the probe on all five
  tries; an Explorer window, the Properties sheet and 40 of 40 freshly
  written files passed on the first. One known false refusal: a reader
  that shares read and delete but not write. Holders are named through
  Restart Manager (read only, never `RmShutdown`); a program of another
  session is never named, shown or logged, and nobody is named when Setup
  itself runs in session 0 (started as SYSTEM by a management tool or a
  scheduled task: that session also holds other accounts' processes).
  To tell Garim from another holder, Setup opens a holder of its own
  session with `PROCESS_QUERY_LIMITED_INFORMATION` only to read the path
  of its program file (`QueryFullProcessImageNameW`), compares it with
  the installed host's path and discards it; a process that cannot be
  opened or read is treated as another program; the path is never shown
  or logged; a program of another session is never opened. (VS Code's
  updater, Chromium's uninstaller and Squirrel identify their own
  processes the same way, cited in the installer's sources; Restart
  Manager's name is documented only as "the user-friendly name" and can
  change with a version resource and a translated window title. Added
  2026-12-09 with the change that gave the executables a version
  resource; entered by the coordinator from the Windows lane's design;
  wording to be reviewed by the maintainer.)
  [2026-12-21:
  in the update mode Setup first asks Windows for the session of the
  process whose id Garim passed (which opens that process for query
  only), and opens it to wait for its end and to read its program's path
  only when that session is Setup's own. (Entered by the coordinator;
  wording to be reviewed by the maintainer.)]
  Setup refuses a command line with `/CLOSEAPPLICATIONS` or
  `/FORCECLOSEAPPLICATIONS`, and a `/LOADINF=` file that sets
  `CloseApplications` or `ForceCloseApplications` (read as the engine
  reads them, L747-749), before anything else (token
  `close-applications`): the engine lets `/CLOSEAPPLICATIONS` override
  the script's `CloseApplications=no` (`jrsoftware/issrc` at `is-6_7_1`,
  `Projects/Src/Setup.MainFunc.pas` L3701-3703: `if InitCloseApplications
  or ((shCloseApplications in SetupHeader.Options) and not
  InitNoCloseApplications)`), and would then run its own Restart Manager
  step after Garim's checks, log every holder's name of any session and,
  in a silent run, shut the programs down (`Setup.WizardForm.pas`
  L2655-2668). `/FORCECLOSEAPPLICATIONS` alone starts nothing and is
  refused all the same, since it asks for closing; `/RESTARTAPPLICATIONS`
  cannot turn closing on and is not refused. A refusal offers no retry
  inside the run: the page shows the sentence and Cancel, and Setup is
  run again (exit 7 in an interactive run too). [2026-12-28: since the
  page of that day stands before it, a refused Preparing page has Back
  too: Back returns to that page and Install checks again; Cancel there
  still ends with exit 7 and no question.] A refused uninstall exits
  1, which is also the engine's code for "No" at its confirmation, and
  shows its message only when it is not silent (Windows' quiet uninstall
  command is `/SILENT` without `/SUPPRESSMSGBOXES`; a box there would
  hang a deployment tool). The
  refusal sentence, names included, is written by the engine into a log
  the caller asked for. Garim names at most three programs and says "and
  others", cuts a name at 60 characters and leaves services out, where
  Inno Setup's own list (`Setup.WizardForm.pas` L2084-2091) and Git for
  Windows' page show the holders they find, uncut, services included: one line of
  sentence holds three; a name is another program's text; "close its
  windows" does not fit a service, and on ARM64 Windows lists its
  translation service beside every x86 holder
  (`platform/windows/installer/README.md`).
- **Refusals change nothing**: Setup exits 7 with a token (`dir`, `acl`,
  `runtime-missing`, `downgrade`, `in-use`, `close-applications`) in a log the caller asked for;
  [Changed 2026-12-21: the update mode adds three tokens,
  `update-arguments`, `host-not-asked` and `host-stayed`, and one way a
  refusal does change something: a refusal made AFTER Setup has set
  Garim's event (`in-use` from the last probe, `host-stayed`) comes after
  Garim has closed itself or been asked to; Setup then starts Garim again
  with the outcome. The mode's early `in-use` (a filter held, found
  before Garim is asked) names no program: the Garim that stays tells
  the user. (Entered by the coordinator; wording to be reviewed by the
  maintainer.)]
  1 on the wrong machine; 2 when the user cancels before the installation
  starts (the engine's code, also on the runtime page); 4 or 5 for a
  failure while installing. No log
  unless asked. A silent run is `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART
  /LOG="<path>"`. The uninstaller's exit codes are the engine's, and it
  returns before its copy in the temporary directory has finished removing
  files (Inno Setup's help), so its exit does not mean done.
- **Unsigned for the first release unless the guest rows change that**
  (maintainer: see what Smart App Control blocks, then decide). ADR-0003
  and ADR-0019's Authenticode sentence are amended when that is decided.
  [Decided 2026-12-21: unsigned. Entered by the coordinator; wording to
  be reviewed by the maintainer.]
- A failed first install is rolled back and the script removes the
  filter's keys of both views. The uninstaller removes both views' keys
  itself and leaves the user's settings; a downgrade is refused. Windows
  10 on ARM and 32-bit Windows are refused (ADR-0009).

### Consequences

- Good, because a user installs with two clicks and the camera exists afterwards, or the install fails loudly.
- Good, because nothing of Microsoft's is redistributed and nothing is fetched by Setup.
- Bad, because a machine without the runtime must fetch Microsoft's package by hand before Setup proceeds.
- Bad, because a failed UPGRADE is not rolled back by the engine: host and filter may differ in version until Setup runs again (the filter then shows "Garim is not running", never a raw frame).
- Bad, because an unsigned Setup meets SmartScreen, and Smart App Control blocks unsigned code its cloud service cannot vouch for, with no per-app bypass.
- Bad, because `HostPath` is not written yet (ADR-0019's gates are not all on main): an app that reads Garim Camera sees "Garim is not running" until the user starts Garim. [2026-12-21: no path is written any more (ADR-0021); the cause of "Garim is not running" there is that the filter does not call the start step until ADR-0019's conditions hold. (Entered by the coordinator; wording to be reviewed by the maintainer.)]
- While unsigned, the ONNX Runtime library is not covered by a signature as ADR-0019 says; its protection is the administrator-only directory (ADR-0021). ADR-0019 is amended with this ADR's acceptance.
- Bad, because Edge and Chrome hold the filter until their last window closes (closing a tab is not enough: measured), so an update needs them closed; Setup names them.
- License consequence: Inno Setup's licence is permissive ("All redistributions in binary form must retain all occurrences of the above copyright notice and web site addresses"; since 6.5.0 its author asks, "not strictly required", that users with annual revenue above USD 5000, donations counted, buy a licence; Garim has neither). The FSF: "The installer and the files it installs are separate works." Its Setup stub and uninstaller are shipped unmodified, so `THIRD_PARTY.md`'s "Bundled at packaging time" gains a row with the installer.

### Confirmation

Script tests for staging and the sentences run on both Windows runners
(#509). Owed with the installer itself: `check_install.ps1` in CI, in the
job that builds the filters (install, both views' keys, the refusals' exit
code and tokens, uninstall); the in-use refusal lands in a change of its
own after the first installer, and the hands-on rows in a fresh guest (the pages in
both languages; the elevation prompt; SmartScreen; Smart App Control; a
machine that never had Visual Studio; a second account).

Added 2026-12-23 (#941): Setup's refusal of a computer it does not support
is said in Garim's own sentence, one per Setup, naming the Windows and the
processor it needs. (Inno Setup shows one message for a processor it does
not allow and for a Windows under its minimum, worded about "the version
of Windows"; each Setup overrides it. Worded by the UI and Windows lanes;
entered by the coordinator; wording to be reviewed by the maintainer.)

## Pros and Cons of the Options

- **NSIS**: zlib licence; used by OBS and Tauri apps; but not on `windows-latest`, no ARM64 stub, and registration of 64-bit DLLs, in-use handling and the uninstall entry are all by hand.
- **WiX / MSI**: MS-RL (the FSF: "incompatible with the GNU GPL"; avoidable only with no WiX custom action and no Burn); 3.14 is on `windows-latest`, v4 and later are a download per build and v6 and later binaries are under a maintenance-fee EULA; Alacritty, Rio and RustDesk use it.
- **MSIX**: an unsigned package installs only through PowerShell, which Microsoft says not to use for wide distribution; in-process modules in other programs are not permitted.
- **One-window engines**: per-user only, or MS-RL; a window of Garim's own over the silent engine is parked as later work.
- **Inno Setup**: on all four Windows runner images, ARM64-aware, `regserver` per bitness, documented exit codes, dark mode since 6.6; Setup itself is a 32-bit program. Used by WezTerm, Zed, espanso, Chatterino.

### An existing directory with foreign rules: refuse, do not reset

Setup refuses (`acl`) when `Program Files\Garim`, or ANY existing
directory below it, is a reparse point, cannot be listed or has
attributes that cannot be read, has no DACL, an empty DACL or a protected
one, is owned by anyone but Administrators, SYSTEM or TrustedInstaller,
carries a non-inherited entry that is not a deny, a conditional allow
entry (inherited or not) or any quoted string in its DACL's text, or
carries an allow entry, inherited or not, that grants more than read and
execute to anyone but Administrators, SYSTEM, TrustedInstaller, or
CREATOR OWNER on an inherit-only entry. The owner rule and the rights
rule are applied to Program Files itself too.
It states what ADR-0021 means (only an administrator writes the
directory) and not how an entry got there: a directory an administrator
moved from elsewhere keeps entries that are flagged inherited. This is
stricter than every precedent read, and none refuses on owner or entries:

- WireGuard for Windows (`WireGuard/wireguard-windows`,
  `conf/path_windows.go` at 6ece77bc, L64-124) accepts its top directory
  as it is, refuses its data directory only when that is a reparse point
  or resolves elsewhere, and otherwise FORCES owner and a protected DACL
  on it.
- Chromium (`chromium/chromium`, `chrome/installer/mini_installer/mini_installer.cc`
  at 269cfc2f, L566-590, L645-672) gives its work directory a random name
  and a protected DACL at creation and never reuses an existing one; that
  is not open to Garim, whose filters are registered by a fixed path
  (ADR-0021).
- Mozilla (`mozilla-firefox/firefox`,
  `toolkit/mozapps/update/common/commonupdatedir.cpp` at dbe4d1b8, L39-46,
  L448-453, L707-722)
  moved its update directory to a new FIXED name with a UUID in it, to
  try to ensure that its code creates the directory with the right permissions and no
  longer meets one made by older versions; a directory that already
  exists under the new name is accepted as it is.
- Inno Setup's `[Dirs] Permissions` (`jrsoftware/issrc`,
  `ISHelp/isetup.xml` at `is-6_7_1`, L1477-1481) only adds entries, and
  Windows Installer's LockPermissions "attempts to preserve the security
  on objects that already exist".

Garim refuses because the directory holds code that other programs load:
only an administrator or other software can have made a directory with
foreign rules under Program Files, Garim cannot know what else was put
into it, and forcing the rules would bless whatever already sits beside
the host and the filters. A refusal changes nothing, says why, and the
remedy is one step (remove or rename the directory). Costs: a machine
whose Program Files grants a group write access cannot install Garim at
all. A feared cost was looked for and not produced. Measured on
Windows 11 ARM64 build 26300 over an administrator's SSH log-on, which
carries the full token: a directory made under Program Files was owned by
the Administrators group with `nodefaultadminowner` absent, with it set to
1 (new log-on, and again after a restart), with UAC off, and with UAC off
and the value 1. Whether the policy value was in effect is not proven by
these rows. Not measured: an interactive log-on elevated through the UAC
prompt (the guest's console account is not an administrator), a domain
policy, Windows 10. The interactive row is owed on the fresh guest before
the first release. If a user is ever refused on a directory an earlier Garim made,
the rule changes to WireGuard's (refuse a reparse point and a non-empty
unknown directory; force the rules on what Setup creates or finds empty).

## More Information

Sources, re-read at the primary pages on 2026-12-08 by this ADR's red team
unless marked. Microsoft: https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist
("The version of the Redistributable installed on the machine must be the
same or later than the version of the MSVC Build Tools used to create your
application"; the addresses `https://aka.ms/vc14/vc_redist.x64.exe` and
`.arm64.exe`), https://learn.microsoft.com/en-us/cpp/porting/binary-compat-2015-2017,
https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files
(the key; `Version`, `Major`, `Minor`, `Bld`, `Rbld`),
https://learn.microsoft.com/en-us/windows/msix/package/unsigned-package,
and the Smart App Control FAQ. Inno Setup: https://jrsoftware.org/files/is/license.txt,
its source at tag `is-6_7_1`; the `windows-latest` and `windows-11-arm`
runner images carry 6.7.1 (6.7.4 exists; the installer is built with what
the image carries, 6.7.0 or later). [2026-12-21: read "6.7.1 to 6.7.4" for "6.7.0 or later": the
script has always refused a version older than 6.7.1, and now also
refuses one newer than 6.7.4 until the code the update mode rests on
has been read again; 6.7.2 to 6.7.4 were compared with 6.7.1 at source.
An image that moves past 6.7.4 fails the installer jobs until then:
intended. (Entered by the coordinator; wording to be reviewed by the
maintainer.)] OBS registers its camera from its installer
and names holding programs with Retry/Cancel (`obsproject/bouf@0c74f10c`,
`extra/nsis/mp-installer.nsi` L234, L363-365) and ships ARM64 without an
installer (`obsproject/obs-studio`, `.github/actions/windows-signing/config_arm64.toml`):
no precedent was found for installing an Arm64X DirectShow filter. Zed
(`crates/zed/resources/windows/zed.iss` at 990491f0: `MinVersion=10.0.16299`,
`CloseApplications=force`, per user) and Chatterino
(`.CI/chatterino-installer.iss` at 1b2b630f, L129-131: the key's `Minor`
against the runtime it ships). ProtonVPN and Salt: the lane's reading, not
re-read. FSF: https://www.gnu.org/licenses/gpl-faq.html#GPLCompatInstaller
and its licence list (MS-RL). Measured in the Windows 11 ARM64 guest: Edge
and Chrome hold the filter until their last window closes; the runtime key
in both views; the linker version. Relates to ADR-0003, ADR-0009, ADR-0010
(Setup opens no connection), ADR-0019, ADR-0021. Minimums: on x64 Windows
10 build 19044 (21H2, which is also LTSC 2021, supported by Microsoft
until 2027; 22H2 is 19045), stated as untested on Windows 10; build 22000
on ARM.

## Amendment, 2026-12-28: Setup says what it does before it installs (#1043)

Decided by the coordinator on the maintainer's word of 2026-12-28 to have
the Windows files signed through SignPath Foundation (prepare now, apply
after 0.1.0); wording to be reviewed by the maintainer. SignPath's
conditions (https://signpath.org/terms, read that day) ask that software
"must not modify the user's system configuration without proper
warnings"; Garim's Setup registers a camera for every user and showed no
page that said so (the Ready page's memo was empty).

A run with a window shows ONE page of Garim's own first, on a first
install and on an upgrade by hand alike: a title, a subtitle and a
read-only box that wraps and scrolls, holding five paragraphs from
`i18n/*/installer.ftl` (`installer-does-*`): what is installed and where
(Program Files, the Start menu, for every user); that the camera "Garim
Camera" is registered for every user; where it is removed (Windows'
Settings > Apps; Garim's settings folder is kept); the update check and
download (with automatic updates on, which is how it starts out: shortly
after a start and about once a day; a newer version is downloaded and,
after Garim says so in its window, its Setup started; Windows then asks);
what those requests carry (nothing about the user or the computer beyond
what any request carries: GitHub sees the network address, and a download
shows that the copy is not the newest) and where it is switched off; and
the privacy statement's address as plain text (not a link: Inno opens a
link elevated when Setup was started elevated, `Setup.SpawnClient.pas`
L180-183 at is-6_7_1). The page's button is Install, or Next when the
runtime page follows; it has no Back. The runtime page gains Back, which
is off, with Install and Cancel, while Microsoft's installer runs. No
Inno message carries any of the text, so it does not depend on which
`.isl` exists for a language. A silent run (`/SILENT`, `/VERYSILENT`, and
the Setup that Garim's own update starts) shows no page and waits for
nothing.

No installation option switches the update check off: the page says what
is requested and that Settings > Automatic updates switches it off.
SignPath's condition on software that "collects user data and transfers
it to systems not specified by the user" (a policy shown during
installation and an installation option) is read as not triggered:
Garim's requests carry no identifier and no user data; the question is
put to SignPath with the application. If an option is required, it is a
second change (a box that makes the app write its own setting as the
user who started Setup, or a machine-wide default the app reads; Setup
writing the per-user settings file itself is not an option).

Considered: the Ready page's memo (it does not wrap:
`Setup.WizardForm.dfm` L541-544); `InfoBeforeFile` (a file per language
outside the Fluent route); a checkbox for the update check (above).
Precedent (the Windows lane's reading at pinned commits, in its plan and
design notes): optional changes get described checkboxes (VS Code, Vim,
OpenSC, Git for Windows, Rainmeter); required ones are mostly said
nowhere (OBS registers its camera unannounced); one script says a
required system change in sentences before installing
(nrodear/StaticCodeAnalyser `installer/StaticCodeAnalyserSetup.iss` at
e851eeb7, L246-260); two installers of self-updating programs offer the
update switch in Setup (secblitz/Secblitz `installer/setup.iss` at
0b4dc7ed, L106; CoPrime69/ShiftDrop `installer/ShiftDrop.iss` at
10a584b8, L102) and Git for Windows makes it a component.

Seen in the Windows lane's guest (Windows 11 ARM64, CI's ARM64 Setup of
eedb4274, 2026-12-28): the page first, in English and Korean, light and
dark, at 100 % and 125 %: five paragraphs wrapped, nothing cut, no
scrolling needed; Install installs; a windowed upgrade shows it again;
`/SILENT` shows progress only and `/VERYSILENT` nothing, 0.4 s from the
command line to copying; a refusal with Back and Cancel as above; with
the runtime missing: Next, the runtime page with Back, the download and
Microsoft's installer with every button off, then Install. Limits: the
box breaks Korean lines between any two syllables (Windows' edit
control), so some lines break inside a word; 150 % scaling, a consent
prompt (Setup was started elevated), the x64 Setup on a device and
Windows 10 were not seen.

- **Amendment, 2026-12-29: a fourth outcome value from Setup.** The sentence above that Setup starts Garim with `--update-outcome=<installed|in-use|failed>` named a closed set of three. With ADR-0032 Garim has a capture process, and Setup's probe of `garim-app.exe` after the host has gone can find that file held by Garim's own process (a capture process whose thread is inside a driver request that does not return; or a Garim that a camera reader started in those seconds). `in-use` is then shown as "a program was using Garim Camera", which is false, and `failed` as advice that meets the same refusal. So Setup sends `held-by-garim` when Garim is AMONG the holders at its last probe (also when another program holds a file too: the general sentence is still true then). The app needs no change: a well-formed value it does not know is shown by its general sentence ("The update did not finish."), as ADR-0029 records; a sentence of its own for this value may follow. Nothing installed or registered changes. Not built at this writing: the Windows lane's installer task, with its own six stages. Known beside it and not changed by it: the uninstaller's and a hand-run Setup's sentence "Garim is open. Quit it from its tray icon and try again." is wrong in the rare state in which only a stuck capture process is left (there is no tray icon). (Entered by the coordinator; wording to be reviewed by the maintainer.)
