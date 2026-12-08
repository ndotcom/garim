---
status: "proposed"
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
finish. What the installer does:

- **One setup program per architecture** (x64; ARM64), each with the x86
  filter and its native one. The wrong machine is refused.
- **Per machine, elevated, one fixed directory**, `Program Files\Garim`,
  resolved from the registry's 64-bit view and compared before anything is
  written; a `/DIR=` that differs, or an existing directory with a foreign
  owner or a non-inherited allow entry, is refused.
- **The installer registers Garim Camera**: each filter through the
  `regsvr32` of its bitness, and Setup reads both registry views back
  before the point of no rollback, so a registration that reports success
  and writes nothing fails the install. First run on Windows therefore has
  no driver step.
- **No Microsoft C++ runtime is shipped** (maintainer, 2026-12-08, the
  third of four options). Setup reads Microsoft's documented key
  `HKLM\SOFTWARE\[Wow6432Node\]Microsoft\VisualStudio\14.0\VC\Runtimes\<arch>`
  and requires `Installed` = 1 and a version at least the linker version in
  `onnxruntime.dll`'s header, read at packaging (14.44 for ONNX Runtime
  1.31.0). When it is missing Setup says so and shows Microsoft's address
  as text with a "Copy address" button; it opens no connection and starts
  no browser. The host itself links the C runtime statically (#499), so
  only that one library needs the installed runtime.
- **Setup starts no program**: an elevated Setup cannot reliably start one
  as the signed-in user. A Start-menu entry; the last page says to open
  Garim from there.
- **In use: refuse, name, never close.** Setup and the uninstaller try an
  exclusive open of the host and each filter; holders are named through
  Restart Manager (read only, never `RmShutdown`); a program of another
  session is never named, shown or logged.
- **Refusals change nothing** and share one exit code (7) with a token in
  a log the caller asked for; no log is written unless asked.
- **Unsigned for the first release unless the guest rows change that**
  (maintainer: see what Smart App Control blocks, then decide). ADR-0003
  and ADR-0019's Authenticode sentence are amended when that is decided.
- The uninstaller removes both views' keys itself and leaves the user's
  settings; a downgrade is refused.

### Consequences

- Good, because a user installs with two clicks and the camera exists afterwards, or the install fails loudly.
- Good, because nothing of Microsoft's is redistributed and nothing is fetched by Setup.
- Bad, because a machine without the runtime must fetch Microsoft's package by hand before Setup proceeds.
- Bad, because a failed UPGRADE is not rolled back by the engine: host and filter may differ in version until Setup runs again (the filter then shows "Garim is not running", never a raw frame).
- Bad, because an unsigned Setup meets SmartScreen, and Smart App Control blocks unsigned code with no per-app bypass.
- Bad, because Edge and Chrome hold the filter until their last window closes, so an update needs them closed.
- License consequence: Inno Setup's licence is permissive (its notice stays in the binary; since 6.5.0 its author asks, without requiring, that commercial users buy a licence; Garim has no revenue). No row in `THIRD_PARTY.md` (a build tool, not shipped code beyond the engine's own stub with its notice).

### Confirmation

Script tests for staging and the sentences run on both Windows runners
(#509). Owed with the installer itself: `check_install.ps1` in an
`installer` CI job (install, both views' keys, the refusals' exit code and
tokens, uninstall), and the hands-on rows in a fresh guest (the pages in
both languages; the elevation prompt; SmartScreen; Smart App Control; a
machine that never had Visual Studio; a second account).

## Pros and Cons of the Options

- **NSIS**: zlib licence; used by OBS and Tauri apps; but not on `windows-latest`, no ARM64 stub, and registration of 64-bit DLLs, in-use handling and the uninstall entry are all by hand.
- **WiX / MSI**: MS-RL (GPL-incompatible unless no WiX custom action and no Burn); a download per build; Alacritty, Rio and RustDesk use it.
- **MSIX**: an unsigned package installs only through PowerShell, which Microsoft says not to use for wide distribution; in-process modules in other programs are not permitted.
- **One-window engines**: per-user only, or MS-RL; a window of Garim's own over the silent engine is parked as later work.
- **Inno Setup**: on all four Windows runner images, ARM64-aware, `regserver` per bitness, documented exit codes, dark mode since 6.6; Setup itself is a 32-bit program. Used by WezTerm, Zed, espanso, Chatterino.

## More Information

Precedents (read at the sources by the Windows lane; pinned in its notes):
OBS registers its camera from its installer and names holding programs
without closing them (`obsproject/bouf@0c74f10c`, `extra/nsis/mp-installer.nsi`);
Zed allows Windows 10 (`crates/zed/resources/windows/zed.iss`); Chatterino,
ProtonVPN and Salt compare the runtime's registry key, each differently;
Inno Setup's behaviour cited from its source at tag `is-6_7_1`. No
precedent was found for installing an Arm64X DirectShow filter (OBS ships
ARM64 as a ZIP). Microsoft: "Latest supported Visual C++ Redistributable
downloads", "C++ binary compatibility 2015-2026", "Redistribute Visual C++
files". Measured in the Windows 11 ARM64 guest on 2026-12-08: the browsers'
hold on the filter; the runtime key in both views; the linker version.
Relates to ADR-0003, ADR-0009, ADR-0019 (`HostPath` stays its registry
value, written only when its gates are on main; off for now), ADR-0021.
Minimums: Windows 10 22H2 on x64, stated as untested there; build 22000 on
ARM (ADR-0009).
