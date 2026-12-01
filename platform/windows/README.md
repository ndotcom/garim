# Garim Camera for Windows (lane B2's spike, part 1)

A minimal DirectShow source filter, "Garim Camera", that any DirectShow
consumer can list and read: 1280x720 in I420, YUY2 or NV12, at 30 frames per
second by default (a consumer may ask for down to 1 per second). It sends a
synthetic test picture with the geometry of spike S1's: a dark grey field, a
moving bar, and the low eight bits of the frame index as blocks, here with
chroma marks under the bar and the set bits so a wrong plane order shows. It
opens no camera, uses no network, writes no file and starts no process.
Frames from the Garim host (the shared-memory ring of `windows-dshow.md`),
the placeholder pictures of ADR-0012 and the start of the host are later
tasks of lane B2. Part 2 of the spike, measurement code on the branch
`spike/vcam-win-part2` only, is described under "Spike part 2" below.

Three DLLs share one CLSID, `{BD570375-D715-4A48-BE3A-45C3C14A4FC7}`, which is
for the spike only (the product filter takes a new one):
`garim-camera-x86.dll` (32-bit consumers, registered in the 32-bit registry
view), `garim-camera-x64.dll` (Intel and AMD) and `garim-camera-arm64x.dll`
(Windows 11 on ARM: ARM64 code for native consumers and ARM64EC code for
emulated x64 consumers in one image, ADR-0009).

## Layout

| Path | What |
| --- | --- |
| `CMakeLists.txt`, `cmake/arm64x.cmake` | one tree per architecture; the Arm64X image from an ARM64 tree and an ARM64EC tree |
| `src/` | the filter: `filter.*` (filter, pin, states, streaming thread), `media_types.*` (format table, validation), `test_picture.*`, `enums.*`, `module.cpp` (object count, class factory, exports), `registration.*`, `identity.h`, `com_util.h` (RAII owners, `debug_log`) |
| `probe/` | `garim-camera-probe`, the test program, and its sink filter (also used by the unit tests) |
| `tests/` | unit tests (one executable per file, `CHECK` from `check.h`, run by CTest) and `load_dll` |
| `scripts/` | `build.ps1`, `check_toolchain.ps1`, `check_binaries.ps1`, `register.ps1` |

## Build and test

Needs Visual Studio 2022 17.11 or later, or a later Visual Studio (linker
14.41 or later, for the Arm64X link), with the C++ tools for x64, x86, ARM64
and ARM64EC, and the CMake that ships with it. `build.ps1` takes the newest
installed Visual Studio, the generator its CMake lists for that major
version, and prints both. The guest builds with 17.14; the CI runners have
Visual Studio 18. The Windows SDK and the C++ standard library are the only
dependencies. The CRT is
linked statically (`/MT`), so the DLLs need no runtime installed into the
consumer's process. Flags: C++17, `/W4 /WX /permissive- /guard:cf`, and
`/CETCOMPAT` on x64 only (Microsoft: "only applicable to the x64
architecture").

```powershell
scripts/check_toolchain.ps1                       # what this toolchain can build
scripts/build.ps1 -Arch x64,x86,arm64,arm64x      # -> build/<arch>/Release
ctest --test-dir build/arm64 -C Release --output-on-failure   # also x64, x86
build/arm64/Release/load_dll.exe build/arm64ec/Release/garim-camera-arm64x.dll
build/x64/Release/load_dll.exe build/arm64ec/Release/garim-camera-arm64x.dll
scripts/check_binaries.ps1                        # dumpbin: ARM64X, exports, no CRT DLLs
```

`arm64x` builds the ARM64 tree first: its link writes a response file
(`/LINKREPROFULLPATHRSP`) that the ARM64EC tree's link reads, adding the ARM64
objects with `/machine:arm64x` and `/defArm64Native`, as Microsoft's "Building
an Arm64X DLL with CMake" describes. `load_dll <dll>` loads a DLL without the
registry and checks the factory, the pin category and `DllCanUnloadNow`.

Style: `clang-format` with the repository's `.clang-format` (LLVM style, no
overrides); CI pins clang-format 19.1.5, the version Visual Studio 17.14 ships.

## Register and remove

In an elevated shell (the keys are in HKLM):

```powershell
scripts/register.ps1 -Install -Dll build/arm64ec/Release/garim-camera-arm64x.dll,build/x86/Release/garim-camera-x86.dll
scripts/register.ps1 -Remove  -Dll build/arm64ec/Release/garim-camera-arm64x.dll,build/x86/Release/garim-camera-x86.dll
scripts/register.ps1 -Query
```

Each DLL is registered by its own `DllRegisterServer` through the regsvr32 of
its architecture (`SysWOW64` for x86). It writes
`HKLM\SOFTWARE\Classes\CLSID\{clsid}` (name, `InprocServer32`,
`ThreadingModel=Both`), registers the filter in the video input device
category with `IFilterMapper2` (`MERIT_DO_NOT_USE`, one output pin of the
three subtypes and `PIN_CATEGORY_CAPTURE`), and sets `DevicePath=garim-camera`
on the category's `Instance` key, which Chromium takes as the device id.
`-SwapX64 -Dll <x64 dll> -Restore <arm64x dll> -Run <exe>` registers the x64
DLL in place of the Arm64X one, runs one program and registers the Arm64X DLL
again in all cases. On the Windows 11 on ARM guest the native `regsvr32`
(an Arm64X image) registered the x64 DLL as well.

## The probe

`garim-camera-probe [--frames N] [--list]` (default 300 frames) lists the
video input devices, picks "Garim Camera" and runs these passes, one line
each with counters and timings:

| Pass | What |
| --- | --- |
| `i420`, `yuy2`, `nv12` | `GetStreamCaps(i)`, `SetFormat`, `ConnectDirect`, Run, N frames, Stop |
| `restart 1..3` | three Run, 30 frames, Stop cycles in one graph (OBS issue 8057) |
| `intelligent-connect` | no `SetFormat`, `IGraphBuilder::Connect` |
| `own-allocator` | the sink refuses to give an allocator; the filter makes its own |
| `pause` | Run, Pause, Run, Stop against a sink that blocks while paused: no sample while paused, `VFW_S_CANT_CUE` |
| `pause-stop` | Run, Pause, Stop: the paused thread takes the stop |
| `null-renderer` | Microsoft's Null Renderer as the reader (skipped if not registered). It has no `IQualProp` on the guest, so only the running state and the connection are asserted, and the line says so |
| `short-sample` | no graph: the sink's allocator hands out samples one byte short of the picture, followed by a guard region: no `Receive`, the guard intact, the stream ends after one `GetBuffer` |
| `receive-s-false` | `Receive` answers `S_FALSE` for 30 frames: the frames keep advancing |
| `receive-fail` | `Receive` answers `E_FAIL` at frame 10: the count stops there; Pause and Run start a new stream; Stop returns within 1 s |
| `stop-in-receive` | no graph: the sink calls the filter's `Stop` from inside `Receive`: that call returns, the stream ends, and a later Run streams from one thread; with everything released, `DllCanUnloadNow` turns `S_OK` within 5 s, which shows the stopped thread has ended |
| `stop-waits` | no graph: the sink holds a `Receive`, `Stop` from another thread returns only after it; then `DllCanUnloadNow` is `S_OK` |

A streamed pass is ok with N frames within 20 s, no repeated frame, no wrong
size or chroma, no more index jumps than ticks the filter skipped (read from
the gaps in the media times it sets), at most one skipped tick per hundred
frames (rounded up), a median interval within 10 % of the
interval, and start times that are never negative, strictly increasing,
no more than one interval ahead of and 1 s behind stream time.

| Exit | Meaning |
| --- | --- |
| 0 | every pass ok |
| 1 | a pass failed its checks (its line says which) |
| 2 | no Garim Camera device |
| 3 | a COM or graph call failed (the call and its HRESULT are printed) |
| 64 | bad arguments |

## Behaviour and where it comes from

- Written from Microsoft's DirectShow documentation, not the base classes.
  Three functions are adapted from libdshowcapture (LGPL-2.1-or-later, see
  `THIRD_PARTY.md`; the upstream notice is repeated in the two source files):
  the `VIDEO_STREAM_CONFIG_CAPS` filling (with a 1 s maximum interval), the
  `IKsPropertySet::Get` pin-category answer and `QuerySupported`.
- Live source, as Microsoft's "Filter States" page describes it: no sample
  while paused, `GetState` answers `VFW_S_CANT_CUE`. The streaming thread
  exists from the first Run to Stop; a filter that is loaded but not run has
  no thread. Pause does not join the thread; Stop sets the state, wakes the
  thread, decommits the allocator and joins (the order of the base classes'
  `CSourceStream::Inactive`). Called from inside `Receive`, on the
  streaming thread itself, Stop does not join: the thread ends after that
  `Receive` returns, keeping the filter and the DLL loaded until it has
  left their code (`FreeLibraryAndExitThread`).
- The streaming thread joins the multithreaded COM apartment, as the base
  classes' `CAMThread` does.
- A deadline missed by more than one interval moves to now plus one
  interval (no burst); the frame index advances by the ticks missed.
- When the stream ends by itself (a failed draw, a sample smaller than the
  picture, or a failure from `Receive`), the graph is not notified (no
  `EC_ERRORABORT`): the picture simply stops. A later Run, also from Paused,
  starts a new streaming thread.
- The pin has its own COM identity but shares the filter's reference count,
  as `CBasePin` does; `DllCanUnloadNow` counts every object (factory,
  filter, enumerators) and `LockServer` (OBS issue 10566); an unlock
  without a lock is ignored.
- Timestamps are stream time from the graph's clock, clamped to zero and
  kept strictly increasing; without a clock the samples carry no time. Media
  times carry the frame index, which advances on skipped ticks too.
- `S_FALSE` from `Receive` (a flushing sink) does not stop delivery, as in
  akvirtualcamera; the base classes stop for good.
- `SetFormat` takes only a canonical 1280x720 type of the three formats with
  an interval of 0 or from 1/30 s to 1 s. On a connected pin it is refused
  with `VFW_E_ALREADY_CONNECTED` unless the type equals the current one. This
  departs from Microsoft's remarks ("it will attempt to reconnect with this
  format"): neither Chromium nor WebRTC calls it on a connected pin, and
  WebRTC's sink answers `QueryAccept` with `S_FALSE` for types it supports.
- Registration in HKLM, not HKCR (which can land in HKCU), as OBS's install
  script checks.

## Messages

The filter writes development lines through `OutputDebugStringW`, prefixed
`garim-camera:` (visible only to a debugger; no file, nothing sent):
registration results, format accepted or refused, connection, stream start
and stop with the number of skipped ticks, and failing HRESULTs. Never a
line per frame and never pixel data. The probe and `load_dll` print counters,
timings and HRESULTs only; they are development tools and are not translated.

## What was shown

On the Windows 11 on ARM guest (Visual Studio Build Tools 17.14, MSVC
14.44, CMake 3.31.6), 2026-11-30: the four trees build without warnings; the
unit tests pass as ARM64, x64 and x86; `check_binaries.ps1` passes; `load_dll` passes for the Arm64X DLL
from an ARM64 and an x64 process and for the x64 and x86 DLLs; the probe
exits 0 as ARM64 and x64 (both reading the Arm64X DLL) and x86, and as x64
with the x64 DLL registered in place of the Arm64X one. The browser, Zoom,
two-reader, idle-CPU and churn rows are recorded with the lane's results.

## Spike part 2

Measurement code for three open questions; it lives on the branch
`spike/vcam-win-part2` and is never merged. With its two CMake options at
their defaults (`GARIM_VARIANT=0`, `GARIM_SPIKE_START=OFF`) the filter is
part 1's.

| Piece | What |
| --- | --- |
| `GARIM_VARIANT` (`src/identity.h`) | the identity row: 0 part 1's camera; 1 `Garim Spike ARM64` (`{4CCA4BE0-DAD0-44AB-ABE5-D955ABB6AFAA}`); 2 `Garim Spike x64` (`{6B147D05-C1C0-4014-92BE-CB77FC590EA7}`); 3 `Garim Spike Forwarder` (`{CC962E2F-3276-4F13-A551-C69DA4047921}`). Each has its own `DevicePath` |
| `forwarder/` | the Arm64X pure forwarder `garim-camera-fwd.dll` (ADR-0009 item 1): no code, its four exports forward to `garim-camera-arm64.dll` in ARM64 processes and to `garim-camera-x64.dll` in x64 ones (both variant 3) |
| `GARIM_SPIKE_START` (`src/spike_start.*`) | at the top of each new streaming thread, under no lock, the filter starts `garim-spike-stub.exe` from its own directory: `a` plain (`CREATE_DEFAULT_ERROR_MODE`, as akvirtualcamera), `b` with `CREATE_BREAKAWAY_FROM_JOB` only when the job kills on close and allows breakaway (Firefox's rule), `c` with it always (Chromium, Firefox's crash reporter) and, if `c` failed, `r` plain again. Errors are logged and dropped (ADR-0012). Only the DLL starts stubs: the same code linked into a test executable does nothing (`spike_start_test`) |
| `stub/` (`src/spike_result.*`) | `garim-spike-stub.exe`, a Windows-subsystem program: measures its job, its immediate job's limits (kill on close, breakaway, silent breakaway: a null job handle reads only the immediate job), integrity, AppContainer and Administrators membership, waits 10 s, and returns the facts as its exit code (tag `0x26A7` in bits 16-31 with bits 12-15 zero, bit 10 set). Command line: `"<stub>" garim-spike <variant> <reader pid> <previous error> <start time>` |
| probe `--name <camera>` | the camera the passes or `--once` open (default `Garim Camera`); only one of the four names in `src/identity.h` is accepted (else exit 64), so a mistyped name can never open a real camera |
| probe `--list` | prints its own facts first, then every video input device, real cameras included: name, `DevicePath`, and the HRESULT of `BindToObject`, which loads each device's filter but opens no stream (listed and loadable are separate). Exit 0 when it could enumerate |
| probe `--once [--hold <ms>]` | prints its own facts first, then one graph, one Run, 30 frames, `--hold` more ms running, Stop. Exit 0 ok, 1 too few frames, 2 not listed, 3 a call failed |
| probe `--in-job` | first of all, puts the probe into a new job with kill-on-close only (its handle is never closed). Exit 3 if that fails |
| probe `--watch <s>` | every 100 ms, finds new `garim-spike-stub.exe` processes (checked by image path after opening), reads their command line from outside (undocumented `ProcessCommandLineInformation`, as System Informer does; the parent id stands in if it fails), and when one exits prints variant, reader, `previous_error`, the two raw FILETIMEs (`start_time` from the command line, the stub's `created`) and the delay between them in whole milliseconds, lifetime, exit code, decoded facts or "not a result", whether it was in a job seen from outside, and whether its reader was still alive. A stub created before the watch started is printed once as `pre-existing` and not counted. At most 64 stubs are recorded (said once when reached). Run it as ARM64, elevated, before the reader |
| probe `--as <medium\|low> -- <command line>` | runs the command line (verbatim) with a constructed token: the probe's own, Administrators and S-1-5-114 deny-only, every privilege but SeChangeNotify removed, the label lowered, the default DACL and the token's own DACL granting the user. It inherits only the standard handles. Exit: the child's; 4 if the token or the start failed. Not the filtered token of an interactive logon: elevation type and linked token are the caller's, privileges are cut further than UAC's, and the owner (`TokenOwner`, printed as "the user", "Administrators" or "another SID") is the caller's. The child stays in the caller's job |

None of these writes a file, opens a network connection, makes a named
object or a pipe; output is counters, ids, HRESULTs and facts on stdout.

Reading the watcher's lines:

- A variant shown as missing was not seen within one 100 ms poll of its
  start: a stub that exits that fast looks the same as a start that failed.
  A failure of `a` or `b` shows only as the next variant's
  `previous_error` (and of `c` as `r`'s).
- `delay` is the stub's creation time minus the start time on its command
  line, both FILETIMEs; the resolution of the kernel's creation time is not
  established, so small delays are not meaningful.
- A stub killed by its job's kill-on-close exits with 0 (measured in the
  guest: `probe --in-job --as medium -- <stub>`, the probe killed after
  3 s), which decodes as "not a result".

What a `-start` build is not:

- The starts run on the streaming thread before the first frame, so the
  first-frame and Stop timings of a `-start` build include up to four
  `CreateProcessW` calls and are not measurements of the filter.
- The stub's command line carries the reader's process id. The product's
  start request must not: ADR-0012, "the start request carries nothing".
- Output pasted anywhere (an issue, a pull request, a report) has the paths
  with the user name removed: `--as` and the build lines print full paths.

### Build

```powershell
scripts/build.ps1                                       # part 1's trees, as before
scripts/build.ps1 -SpikeStart -Arch arm64,arm64x,x86    # build/arm64-start, arm64ec-start (Arm64X + ARM64 stub), x86-start
scripts/build.ps1 -Variant 1 -Arch arm64                # build/arm64-v1
scripts/build.ps1 -Variant 2 -Arch x64                  # build/x64-v2
scripts/build.ps1 -Variant 3 -Arch arm64,x64,forwarder  # build/arm64-v3, x64-v3, forwarder
ctest --test-dir build/<tree> -C Release --output-on-failure
scripts/check_binaries.ps1                              # every DLL, as before, plus the rule below
scripts/check_binaries.ps1 -Forwarder                   # ARM64X; exports forward per view; no garim-camera import
scripts/check_binaries.ps1 -Start                       # only the rule: CreateProcessW in -start DLLs, every view, and in no other
```

There is no x64 `-start` tree: on Windows on ARM the Arm64X `-start` DLL,
with the ARM64 stub beside it, also serves emulated x64 readers. The
forwarder is built by Microsoft's steps ("Building an Arm64X pure forwarder
DLL"), from the ARM64 developer environment (`vcvarsall arm64`), with the
page's import libraries (`link /lib /machine:x64 /def:foo_x64.def
/out:foo_x64.lib` and the ARM64 one) and its link line, which lists them and
does not pass `/nodefaultlib`. The `/name:` given to the import libraries
is this spike's own (its `.def` files are not named after the targets).
Measured in the guest with `check_toolchain.ps1`'s `/Zl` and
`/nodefaultlib`: without the import libraries the link fails with LNK2001 on
every forwarded name; with them, on `__os_arm64x_dispatch_icall` and
`__icall_helper_arm64ec`.

### Run

From a directory other than `build/forwarder` (the targets must be found
beside the forwarder):

```powershell
build\arm64-v3\Release\load_dll.exe <path>\garim-camera-fwd.dll   # loaded: ...garim-camera-arm64.dll
build\x64-v3\Release\load_dll.exe <path>\garim-camera-fwd.dll     # loaded: ...garim-camera-x64.dll
scripts/register.ps1 -Install -Dll <path>\garim-camera-fwd.dll       # elevated; prints the path written
scripts/register.ps1 -InprocPath <path>\garim-camera-fwd.dll -Clsid '{CC962E2F-3276-4F13-A551-C69DA4047921}'
build\arm64\Release\garim-camera-probe.exe --list
build\arm64\Release\garim-camera-probe.exe --name "Garim Spike Forwarder" --once
build\arm64\Release\garim-camera-probe.exe --watch 25                # before the reader
build\arm64\Release\garim-camera-probe.exe --as medium -- build\arm64\Release\garim-camera-probe.exe --once
build\arm64\Release\garim-camera-probe.exe --in-job --once --hold 15000
build\arm64-start\Release\garim-spike-stub.exe garim-spike a 0 0 0   # a baseline stub
```

Unit tests added: `identity_test` (the four rows differ in CLSID, name
and `DevicePath`, CLSID and string agree, no spike name starts with
"Garim Camera", row 0 is part 1's, the built row is the one in use) and
`spike_result_test` (every fact round-trips through the exit code; common
exit codes, crash codes and malformed tags are not results; the breakaway
rule in all eight cases; the exact command line, with a space in the path,
the largest numbers, and a buffer one character short; the watcher's parse
of that line, also with the marker inside the quoted path, and its refusal
of truncated or malformed lines; Microsoft's integrity RID ranges; the test
process measuring itself; its own command line read from outside, and a
refusal when it does not fit). `spike_start_test`, in `-start` trees only: a
test executable that runs `start_stubs` starts no stub.
