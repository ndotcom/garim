# Garim Camera for Windows: the DirectShow filter

A DirectShow source filter, "Garim Camera", that any DirectShow consumer can
list and read: 1280x720 in I420, YUY2 or NV12, at 30 frames per second by
default (a consumer may ask for down to 1 per second). It reads the frames
the Garim host writes into its shared section (ADR-0021), converts each to
the negotiated format, and sends a placeholder when it has no fresh frame
(below). While its graph runs it keeps a record in the host's readers table
and sets the host's wake event, so the host knows someone reads (below). When
a streaming run finds no host it starts one, if the installation says where
it is (below). It opens no camera, uses no network and writes no file. Not
here yet: the forwarder form of Arm64X and the two-CLSID listing check of
ADR-0009.

Three DLLs share Garim Camera's one CLSID,
`{D75DA6C3-A8AB-4E26-A7D9-52FCAD776E24}`, the product's, fixed for good
(ADR-0021): `garim-camera-x86.dll` (32-bit consumers, registered in the
32-bit registry view), `garim-camera-x64.dll` (Intel and AMD) and
`garim-camera-arm64x.dll` (Windows 11 on ARM: ARM64 code for native
consumers and ARM64EC code for emulated x64 consumers in one image,
ADR-0009). Its text is defined once, as `GARIM_CAMERA_CLSID_TEXT` in the
generated `src/garim_transport.h` (from `cbindgen.toml` in
`crates/garim-vcam`, compared with the Rust constant `CAMERA_CLSID` by a
garim-vcam test); `src/identity.h` writes the same GUID as `kCameraClsid`
for COM, and `tests/transport_layout_test.cpp` checks that the two agree.
`scripts/register.ps1` reads the text from the header. The installer's
script, `installer/garim.iss`, holds a copy of the text as a literal,
which `the_class_id_is_a_literal_equal_to_the_header_s` in
`scripts/tests/installer_scripts.tests.ps1` holds equal to the header's
(case, braces and digits).

## Layout

| Path | What |
| --- | --- |
| `CMakeLists.txt`, `cmake/arm64x.cmake` | one tree per architecture; the Arm64X image from an ARM64 tree and an ARM64EC tree |
| `src/` | the filter: `filter.*` (filter, pin, states, streaming thread), `frame_source.*` (open, trust, map and let go of the host's three objects), `reader_record.*` (the record in the readers table: claim, count, judge the host's beat, let go; the slices of the frame wait), `frame_reader.*` (one tick's read: the sequence checks, freshness, which placeholder), `host_start.*` (whether and how the host is started), `section_check.*` (the header verdict, freshness arithmetic), `convert.*` (BGRA to the three formats, the neutral fill, the "Garim is not running" picture from `not_running_picture.inc`), `media_types.*` (format table, validation), `enums.*`, `module.cpp` (object count, class factory, exports), `registration.*`, `identity.h`, `com_util.h` (RAII owners, `debug_log`) |
| `probe/` | `garim-camera-probe`, the test program, and its sink filter (also used by the unit tests) |
| `tests/` | unit tests (one executable per file, `CHECK` from `check.h`, run by CTest; `test_section.h` writes test sections as the host does), `load_dll`, and `start_child` and `start_job_helper` (host_start_test's child and its helper in a job), and `registers_nothing` (a COM server that registers nothing, for the installer's tests) |
| `scripts/` | `build.ps1`, `check_toolchain.ps1`, `check_binaries.ps1`, `register.ps1`, `package.ps1`, `installer_messages.ps1` and `check_install.ps1` (below; their tests in `scripts/tests/`) |
| `installer/` | `garim.iss`, the setup program's Inno Setup script, and its README (how to build and run it, exit codes, limits) |

`tests/import_search/` holds three Rust fixtures, not part of the filter:
`planted.rs` (a DLL with one export), `needs_planted.rs` (a DLL that
imports it) and `control.rs` (a program that imports `needs_planted`). A
Windows test of `garim-app` (`harden`) builds them with `rustc` to show
where a library's imports are searched; clippy does not cover them, CI
checks their formatting.

On Windows a development run or a test refuses an ONNX Runtime library
path written with `/` (in `GARIM_ONNXRUNTIME_TEST_LIBRARY` or
`--onnxruntime`) before the load, and the log says `kind="before-load"`;
write the path with backslashes.

## Build and test

Needs Visual Studio 2022 17.11 or later, or a later Visual Studio (linker
14.41 or later, for the Arm64X link), with the C++ tools for x64, x86, ARM64
and ARM64EC, and the CMake that ships with it. `build.ps1` takes the newest
installed Visual Studio, the generator its CMake lists for that major
version, and prints both. The guest builds with 17.14; the CI runners
`windows-latest` and `windows-11-arm` have Visual Studio 18, and
`windows-2022` has Visual Studio 2022, which builds all four trees there
too. The Windows SDK and the C++ standard library are the only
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
scripts/check_binaries.ps1                        # dumpbin: ARM64X, exports, no CRT DLLs, no process start
```

`arm64x` builds the ARM64 tree first: its link writes a response file
(`/LINKREPROFULLPATHRSP`) that the ARM64EC tree's link reads, adding the ARM64
objects with `/machine:arm64x` and `/defArm64Native`, as Microsoft's "Building
an Arm64X DLL with CMake" describes. `load_dll <dll>` loads a DLL without the
registry and checks the factory, the pin category and `DllCanUnloadNow`.

The filters that ship (x86, x64, Arm64X) state in their version resource
the product (Garim), the maker (Netwalk Studio), the copyright line, the
description "Garim Camera" and Garim's version, which `cmake/version.cmake`
reads from `[workspace.package]` of the repository's `Cargo.toml` (`x.y.z`
only; a suffix fails the configure). CMake fills `src/garim-camera.rc.in`
in for each tree but the ARM64 one, whose DLL is only the native half of
the Arm64X image; `check_binaries.ps1` reads the strings back.

Style: `clang-format` with the repository's `.clang-format` (LLVM style, no
overrides); CI pins clang-format 19.1.5, the version Visual Studio 17.14 ships.

## The transport header

`src/garim_transport.h` is the layout of the transport of ADR-0021 (the
frames section, its slots, the readers table, their constants and the
objects' names) and the camera's CLSID, generated from `crates/garim-vcam/src/windows/layout.rs`
and checked in; do not edit it. After a change to that file, run
`scripts/generate_header.sh` (bash, from any directory) and commit the
result; CI regenerates it and fails when it differs. The header asserts its
sizes and offsets with `static_assert` when compiled as C++, and
`tests/transport_layout_test.cpp` compiles it in every tree.
`tests/section_check_test.cpp` replays garim-vcam's seed corpus
(`fuzz/seeds/windows_frames_header*`, path passed by CMake as
`GARIM_SEEDS_DIR`), so the filter's header verdict is the Rust one for every
seed.

The script refuses to run without the two pinned tools, so every developer
produces the same bytes:

```sh
cargo install --locked cbindgen@0.29.4
python -m pip install clang-format==19.1.5
```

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

A machine that registered a development build from before the product
CLSID still has the keys of the development CLSID
`{BD570375-D715-4A48-BE3A-45C3C14A4FC7}`, which the current DLLs no longer
remove. Remove them, in an elevated shell, from both registry views:

```powershell
reg delete "HKLM\SOFTWARE\Classes\CLSID\{860BB310-5D01-11D0-BD3B-00A0C911CE86}\Instance\{BD570375-D715-4A48-BE3A-45C3C14A4FC7}" /f /reg:64
reg delete "HKLM\SOFTWARE\Classes\CLSID\{BD570375-D715-4A48-BE3A-45C3C14A4FC7}" /f /reg:64
reg delete "HKLM\SOFTWARE\Classes\CLSID\{860BB310-5D01-11D0-BD3B-00A0C911CE86}\Instance\{BD570375-D715-4A48-BE3A-45C3C14A4FC7}" /f /reg:32
reg delete "HKLM\SOFTWARE\Classes\CLSID\{BD570375-D715-4A48-BE3A-45C3C14A4FC7}" /f /reg:32
```

`reg delete` answers "unable to find" for a key that is not there.

## What the host checks

Before each start (at most once a second), the host's transport
(`crates/garim-vcam/src/windows/camera.rs`) checks that the filter is
registered, reading two keys of its own registration under
`HKEY_CLASSES_ROOT` in the 64-bit view and in the 32-bit view: the video
input category's `CLSID\{860BB310-5D01-11D0-BD3B-00A0C911CE86}\Instance\{clsid}`,
and `CLSID\{clsid}\InprocServer32` with a non-empty string default value
(its type and size are asked for, never the path itself). Either view with
both keys is enough; neither gives "Garim Camera missing" (`DriverAbsent`)
and the host creates nothing; a read that fails otherwise is a start error
with its Win32 code logged. No file is opened, so a registration whose DLL
was deleted by hand reads as installed: applications list the camera from
the instance key all the same and fail to open it. Over 1000 checks on the
Windows 11 on ARM guest, one took a median of 69.8 µs and at most 346 µs
with the filter registered, and a median of 31.3 µs and at most 434 µs
without it. `section_host` without the filter registered gives up after
its ten-second start bound with `section_host: Garim Camera is not
installed` and exit status 1; with it registered it prints
`section_host: session=Owner` after feeding.

## Frames from the host

What the filter does on each tick (`frame_source.*`, `frame_reader.*`; the
rules are ADR-0021's and ADR-0012 rule 1's):

- It opens `Local\GarimCamera.2.Frames` read only (`FILE_MAP_READ |
  READ_CONTROL`), never creates it, and trusts it only when its owner is the
  user the filter runs as (compared by value) and its label is medium or
  higher and explicit: set on the object itself, not inherited and not
  inherit-only, as the host writes it (`(ML;;NW;;;ME)`, no flags). A
  section without such a label is refused.
  Then it maps exactly the layout's size and checks the header.
- It reads the newest slot by the sequence rule (two checks around the
  copy, a full barrier after each, a second try with a freshly loaded
  published value), converting BGRA straight into the sample.
- A frame is shown only while its stamp is younger than 333 ms; a tick that
  cannot read a consistent frame sends nothing while the last frame it sent
  is still within that limit. So a real frame stays on a consumer's screen
  at most the limit plus one tick interval (1.33 s at 1 frame per second),
  except in a graph stuck downstream (below; ADR-0021) and after a stream
  that the consumer's own failure ended (a short sample, a failed
  `Receive`): nothing is delivered after that, and the consumer may keep
  showing its last frame until it pauses, stops or runs the graph again.
- With no fresh frame it sends a placeholder: the neutral frame while the
  run's latest sign that a host may feed soon is less than the start-up
  allowance (`kStartAllowanceMs`, 10 s) old, the "Garim is not running"
  picture otherwise (below, "Starting the host"). The filter itself starts
  no host, so its signs come from what another process shows: host frames,
  a "starting" header, a resting host's beat. A reader whose slot keeps
  being overwritten while the published value moves gets the neutral frame.
  The 10 s are the macOS camera extension's measured allowance (ADR-0012
  rule 1); Windows' own start-up time is not yet measured against it.
- It keeps the section while frames are fresh and lets go when a tick finds
  nothing fresh, on Pause and Stop (even while its thread is blocked in the
  renderer's `Receive`), and when a stream ends; it opens again on a later
  tick, so a restarted host is picked up without the consumer doing
  anything. One case holds it longer: a consumer that is running and stuck
  (its renderer never returns from `Receive`) keeps the view while the last
  frames it saw were fresh, and a host restarted meanwhile finds the name
  taken until that consumer moves, pauses, stops or exits.
- Conversion: BT.601 limited range, ADR-0017's one output conversion rule
  (per-pixel luma; chroma on the rounded average RGB of the 2x2 block, or of
  the pair for YUY2). Scalar code.

The driver code holds no user-visible text. The "Garim is not running"
picture (`assets/not-running/not-running.png`, 1280x720, no words: the app
icon and Lucide's `video-off` glyph over the neutral grey) is compiled into
the DLL: `scripts/generate_picture.py` checks the PNG's SHA-256, decodes it
and writes the smallest even-aligned rectangle that holds every pixel other
than the neutral grey as a BGRA array, committed as
`src/not_running_picture.inc` (never edited by hand); CI's format job runs
the generator again and fails on a difference. `draw_not_running` writes the
neutral frame and converts that rectangle into its place by ADR-0017's rule
on every tick that shows the picture. Nothing is read from disk at run
time. The x86 and x64 DLLs carry the array once (about 0.44 MB); the Arm64X
DLL carries it twice, once in each of its two code images.

## Readers

What the filter does in the host's readers table (`reader_record.*`,
`frame_source.*`, the streaming thread in `filter.cpp`; the rules are
ADR-0021's "Readers" and its two amendments of 2026-12-02):

- While its graph runs (never while paused or stopped) it opens
  `Local\GarimCamera.2.Readers` for reading and writing (`FILE_MAP_READ |
  FILE_MAP_WRITE | READ_CONTROL`) and `Local\GarimCamera.2.Wake`
  (`EVENT_MODIFY_STATE | READ_CONTROL`), each trusted as `Frames` is (owner,
  label), and checks the table's header (garim-vcam's readers identity
  check mirrored). It claims the first free record from record 0 by
  compare-and-swap of a nonzero token, which is a mix of the performance
  counter, the process and thread ids and a counter (the output function
  of splitmix's `next()`, `THIRD_PARTY.md`), not random data from the
  system and no address (the table can be read by processes that cannot
  read the reader's memory). It sets
  `Wake` after every claim and every reopen, always after the token is
  stored.
- Its streaming thread counts the record's heartbeat (an interlocked
  increment, only while the record still holds its token; claimed anew
  with `Wake` once the host has freed it) on every wake-up: once per frame
  tick, before `GetBuffer`, and on every slice of its wait for the next
  tick, which is cut into slices of at most 250 ms
  (`GARIM_HOST_BEAT_PERIOD_MS`). So the heartbeat moves at least every
  250 ms plus the time one delivery takes, at any frame rate, also at 1
  frame per second.
- On every such wake-up it looks at the host's beat. When the beat has not
  changed for more than 1000 ms on its own clock
  (`GARIM_HOST_BEAT_TIMEOUT_MS`) it lets go of `Readers` and `Wake`,
  without clearing its record, and remembers the beat. From then on, at
  most once per 250 ms, it opens both, sets `Wake`, and compares: while the
  beat equals the remembered value it closes them again at once; once it
  differs it holds again, counting on, or claiming anew if its token is
  gone. The first open of a run, and the first after Pause and Run, comes
  at once; on a dead table it holds for the timeout and one look.
- Pause and Stop clear the record (compare-and-swap of its own token) and
  close both, from the control thread; a stream that ends clears the record
  its own run claimed, never a newer run's. A reader that had let go and
  is then paused or stopped writes nothing.
- `Frames` keeps its own rule (above): the beat never opens or closes it,
  and freshness never closes the table.
- A reader that cannot open the table for writing (below medium
  integrity), finds it refused (owner, label, header) or finds every
  record taken shows frames and is not counted. With `Readers` open and
  `Wake` not, it claims and counts, and tries `Wake` again at most once
  per 250 ms.

Bounds:

- A dead host's `Readers` and `Wake` are released by every running reader
  within about 1.75 s of the host's death (a beat period, a look, the
  timeout, a look), at any frame rate.
- A reader counts again within two looks (about 0.5 s) of a recovered
  host's first beat, before that host's next scan.
- A lost `Wake` costs one let-go and at most one claim anew.
- A consumer blocked downstream (in its renderer or its allocator) for
  longer than the host's timeout stops counting and is freed by the host;
  when it moves again it claims anew and sets `Wake`.
- A running consumer stuck downstream holds `Readers` and `Wake` as it
  holds `Frames` (the exception under "Frames from the host").
- A consumer killed outright clears nothing: the host frees its record once
  its heartbeat stood still.
- On Windows before 10 1803 (no high-resolution waitable timer) a very
  short last slice can last a timer tick.

Atomic operations across processes of different architectures: the table
is touched only with `ReadAcquire`, `ReadNoFence` and the `Interlocked*`
functions on aligned 32-bit words. Microsoft documents those for memory
shared between processes ("Interlocked Variable Access": "The threads of
different processes can use these functions if the variable is in shared
memory."), and says nothing either way about processes of different
architectures sharing one variable (an ARM64 host with an emulated x64 or
x86 reader); "How emulation works on Arm" does not state it either. LGMP
relies on the same across a host and a guest. The graph tests run ARM64,
x64 and x86 readers against one ARM64 host and show that each claims,
counts and clears; they do not show atomicity under contention, which
needs two writers on one word at once and is not tested. What the unit
tests cannot show either: a missing barrier (the tests run on one thread)
and the real low-integrity reader (the open is refused through a seam).
That the streaming thread beats on its slices is checked by the probe's
`a_graph_at_one_frame_a_second_is_never_freed`: at 1 frame per second the
record's heartbeat must grow by at least 7 in 3 s (slices and ticks give
about 12, ticks alone about 3).

## The probe

`garim-camera-probe [--placeholder | --host-frames N --host-exe <exe>]
[--report-timing] [--frames N] [--list]` (default 300 frames; `--child-reader`
is for the probe's own use) lists the
video input devices and picks "Garim Camera". With `--placeholder` (the
default, no host and no readers table) it runs these passes, one line each
with counters and timings, and every sample of a running graph must be the
"Garim is not running" picture, byte for byte (in `pause`, a sample filled
while the graph was paused is the neutral frame):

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

With `--host-frames N --host-exe <section_host.exe>` the probe starts the
test host (`section_host --pattern`, a `crates/garim-vcam` example) itself,
a short-lived one for each pass that needs the host to go, all in a job
object that kills them when the probe exits:

| Pass | What |
| --- | --- |
| `host i420`, `host yuy2`, `host nv12` | the graph run from Stopped: N frames of the host's pattern, its 16-bit index taking at least two values and never going back, nothing but the pattern and the two placeholders, and the "not running" picture only before the first host frame |
| `host new-media-type` | the same while every sample from the sink's allocator carries a media type of another format: the samples are filled in the negotiated format |
| `pause-lets-go` | paused against a sink that blocks in `Receive`: the section's name goes when the host exits, so the paused filter holds nothing |
| `stop-lets-go` | the sink holds a `Receive` and `Stop`, on another thread, waits for it: the name goes meanwhile |
| `stream-ends-lets-go` | `Receive` fails at the fifth sample: the graph still runs, the name goes with the host |
| `run-after-pause-reads-again` | paused, the first host goes; a new host's frames arrive after Run |
| `stop-in-receive-then-run` | ten times: the sink calls `Stop` from inside `Receive`, the probe calls Run at once on its own thread, and host frames follow |
| `the_host_counts_one_reader_per_running_graph` | two graphs fed at once: the host's count reached 2 (never more), then 0 after both stopped |
| `the_count_returns_to_zero_after_pause_and_after_stop` | one graph counted, then paused: the count goes to 0 while it stays paused; a second host counts it again after Run, and 0 after Stop |
| `a_killed_readers_record_is_freed` | the probe started as `--child-reader` reads host frames and is ended with `TerminateProcess`: counted 1, then 0, with at least one record freed by the host |
| `a_graph_at_one_frame_a_second_is_never_freed` | 20 s at 1 frame per second: one record whose heartbeat grows by at least 7 in 3 s with the same token (read from the table), counted 1, then 0 after Stop, and the host freed nothing (`frees=0`) |
| `a_host_restarted_while_readers_stream_feeds_them_again` | the host is killed while the graph runs; a new host, started at once, gets every name, feeds that graph and counts it (`held=false`); from the kill to the new host's frames no "not running" picture (a timing check when that took 9 s or more) |
| `a_paused_graph_does_not_keep_a_new_host_out` | paused, the host is killed: all three names go; a new host feeds the graph after Run and counts it |
| `a_stop_inside_receive_then_run_keeps_the_new_runs_record` | ten Stop-from-`Receive` and Run rounds: afterwards one record, the same token over 1.5 s while its heartbeat moves (read from the table), counted 1, then 0, nothing freed |

The readers-table passes start `section_host --pattern 100000 --expect
<max>,<last> --within <s>` and read the line it prints at its exit
(`readers max= last= held= frees=`); they judge the values it reached,
never when.

Which checks depend on the machine's scheduling: in a streamed pass, at
most one skipped tick per hundred frames (rounded up), a median interval
within 10 % of the interval, start times no more than one interval ahead of
and 1 s behind stream time; `pause-stop` and `receive-fail`'s Stop within
1 s; no jumped tick after `stop-in-receive`'s Run; no neutral frame between
two host frames; no "not running" picture between a killed host and a new
one when that stretch took 9 s or more. With `--report-timing` these are printed and do not fail a
pass; CI passes it, since hosted runners and emulated readers do not keep a
steady cadence. Without it (the guest runs) they fail as above. Everything
else holds in both: N frames within 20 s, the right size, every sample the
"not running" picture, the neutral frame or the host's pattern as the mode
expects, no repeated tick
(the media times carry the filter's tick index), start times never negative
and strictly increasing, and every state check.

```powershell
cargo build --locked -p garim-vcam --example section_host   # from the repository root
build/arm64/Release/garim-camera-probe.exe --host-frames 60 --host-exe target/debug/examples/section_host.exe
```

| Exit | Meaning |
| --- | --- |
| 0 | every pass ok |
| 1 | a pass failed its checks (its line says which) |
| 2 | no Garim Camera device |
| 3 | a COM or graph call failed (the call and its HRESULT are printed) |
| 64 | bad arguments |

## Starting the host

The shipped filter does not call this step: a reader's run only records
that it wants the host (a beat stores the wish, each new run clears it, and
nothing takes it), so the filter starts nothing. The host is not started
from the filter until the conditions ADR-0019 lists hold (its note of
2026-12-02 on where the host is); `host_start.h` says why the call is absent
rather than behind a build option or a setting. What follows describes the
step as built and tested (`host_start.*`, `frame_source.*`; the rules are
ADR-0012 item 2 and ADR-0021's "Starting the host"), for the change that
restores the call; the import check of the built filters (`check_binaries.ps1`,
`package.ps1`) fails if a filter imports a function that starts a process.

When. A streaming run is the time from Run to the next Pause or Stop. A run
wants a start once: when a beat finds no readers table, meaning the open
fails with `ERROR_FILE_NOT_FOUND` and nothing else (a refused table, a name
held by another kind of object, or a table of another layout is someone
else's, and starts nothing), and the run has neither decided nor been
served. A run is served when a header says "starting", a host frame is
delivered, or the published value moves (a lapped reader). A beat on a
slice of the frame wait only stores the wish; with the call restored, the
tick would take it after its own beat, outside every lock. The decision then reads, in order:

1. the pacing word: one start per 10 s per process, shared by every filter
   of the process (launchd's `ThrottleInterval`); "not yet" settles
   nothing, and a later beat asks again;
2. the process token, row by row, stopping at the first refusal: session 0;
   integrity below medium; an AppContainer; a user who is not the
   session's (the shell window's process runs as another user, or there is
   no shell window); `TokenElevationTypeFull` (an elevated consumer; with
   UAC off the type is Default and is not refused); a restricted token;
   registry virtualization enabled;
3. the host's path, from the installed layout (ADR-0021, "Where the host
   is"). Program Files is Windows' value `ProgramFilesDir` under
   `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion`, `REG_SZ` only, read
   in the 64-bit view (also from the x86 DLL) with no expansion; its text,
   with at most one trailing backslash taken off, must be a drive-letter
   path `X:\` and more, with no `/`, no doubled backslash and no `.` or
   `..` component. A start is tried only when the full path of the
   filter's own module (`GetModuleFileNameW`) is exactly
   `<Program Files>\Garim\filters\<file>`, compared ignoring case and in no
   other spelling (no `\\?\`, no 8.3 name where Windows' text has the long
   one); a copy of the filter anywhere else (a development build, a
   per-user registration of a copy) starts nothing. The host started is
   `<Program Files>\Garim\garim-app.exe`, built from Windows' value and
   never from the module's path, and that path must be on a fixed local
   disk (`GetDriveTypeW` of `X:\` is `DRIVE_FIXED`), with no quote, ending
   in `garim-app.exe`. Nothing starting
   with `\\` (a share, `\\?\`, `\\.\`), no mapped network drive and no
   removable drive: a host on a share would make the consumer open a
   network connection, and the path must name the same file for as long as
   the installation lasts, which a removable drive does not promise (it can
   go, or come back under another letter, while readers run). The check
   reads the path's text and the drive's type only: a link (a junction, a
   symbolic link) inside the path is not followed. What keeps the started
   file Garim's is that only an administrator writes under Program Files,
   with two limits. Windows keeps drive letters per logon session, and a
   program already running as the user may be able to change what `C:\`
   means for that user's own programs (the documented call refuses to
   redefine an existing name outside LocalSystem; a direct way was
   described by Project Zero in 2015 and was not verified on current
   Windows); such a program can start any program itself. And file
   virtualization applies to legacy 32-bit programs, which is one reason
   row 2 refuses a token with virtualization enabled. Setup installs into
   `{commonpf64}\Garim`, Inno Setup's name for the same value, with
   `UsePreviousAppDir=no` and `DisableDirPage=yes`, and refuses a
   directory given by `/DIR=` (its refusal `dir`); it writes nothing for
   this. The names are `GARIM_INSTALL_DIRECTORY_NAME`,
   `GARIM_FILTERS_DIRECTORY_NAME` and `GARIM_HOST_FILE_NAME` in the
   generated header, and `setup_installs_where_the_filter_looks` pins
   `garim.iss` to them. A value Setup accepts and the filter refuses
   (`REG_EXPAND_SZ`, another spelling) means no start and nothing else.

The pacing word is asked first, and the process token is opened only by the
session row, so a run inside another filter's gap reads nothing. The
decision (token facts, the shell window's process, one registry read, the
module's own path, one allocation) would run on the streaming thread once per run; the first look at
the shell window loads user32 there and makes that thread a GUI thread.
Only the creation of the process would run off it, on the thread pool.

A refusal, a missing path and a failed submit are final for the run: it
reads nothing again until the next Run, so a reader refused while the shell
had no window starts no host until its next run. Otherwise the decision stamps the
process's "start under way" word and queues the start on the thread pool,
holding a reference to the DLL until the work item has returned. The work
item calls `CreateProcessW` with the path as the application, the line
`"<path>" --started-by-camera` (`GARIM_STARTED_BY_CAMERA_ARGUMENT`, the
constant `STARTED_BY_CAMERA_ARGUMENT` of `garim-vcam`), no handle
inherited, the environment `CreateEnvironmentBlock` gives the filter's own
token (not the consumer's), the path's directory, `winsta0\Default`, and
`DETACHED_PROCESS | CREATE_UNICODE_ENVIRONMENT | CREATE_DEFAULT_ERROR_MODE |
NORMAL_PRIORITY_CLASS | CREATE_BREAKAWAY_FROM_JOB`; refused with
`ERROR_ACCESS_DENIED` (a job without breakaway), it tries once more without
breakaway; a host created that way lives under the consumer's job and ends
with it if the job kills on close. It waits for nothing. If anything fails it
clears the word, if the word still holds its stamp.

The app accepts `--started-by-camera` as its one argument, alone, in every
build. Until a host without a window is built, such a start takes the
one-instance lock, writes one log line and ends at once, with no window and
nothing shown: exit code 0 whether it took the lock or another Garim holds
it, 1 when the lock could not be tried. So a reader whose filter started the
host would show the neutral frame for the allowance and then "Garim is not
running". The call is added only once ADR-0019's conditions hold (its note
of 2026-12-02 on where the host is). userenv and user32 are loaded from System32
when first needed; the DLLs import neither.

Which placeholder (ADR-0021, "Freshness"; ADR-0012 rule 1). A streaming
run keeps one time, its latest sign that a host may feed soon. On a tick
with no fresh host frame it shows the neutral frame while that sign is less
than the start-up allowance (10 s) old, or while the process's "start under
way" word holds a stamp inside its allowance, and the "Garim is not
running" picture otherwise. Each sign is an event, never a state that
renews itself: a host frame delivered, or the host seen to lap the reader;
a header that says "starting" on a tick after one whose header said
otherwise or that found no frames section under the name (a section that is
there but refused or unmappable, or a name held by another kind of object,
is not absence); a resting host's proof (below); and a gap: a step of the
streaming thread (every beat and every tick) more than the beat timeout
(1 s) after the run's last one, which happens across a sleep, a suspended
process or a stalled machine. A gap counts from that step and is given only
when, since the run's last gap sign, the run has seen a host frame or a
lap, a new "starting", a change of the host's beat, or its first look at a
held table. Nothing ends a count early: a header that says "stopping" does
not decide the placeholder (a camera change writes it as a quit does), and
the filter letting go of the table changes nothing. The word is a second
time beside the sign: a cleared word ends the word's own count and never
shortens a sign's. A tick while the graph is paused delivers the neutral
frame whatever it would say, since a paused renderer may keep that sample
as its still frame.

A resting host's beat is proof of a start (ADR-0021, "Freshness", and its
amendment of that name). A host resting in the tray holds the readers table
and creates Frames only once its camera is open, so a reader that starts
streaming then finds `Readers` and no `Frames`. The run's first look is its
first step on a table it holds (a full table counts; a refused one does
not); a proof is a change of the host's beat seen after that, which a
resting host gives at once when the claim sets `Wake`. A run counts from a
proof once, from its first look (not from the proof), only while the
first look is inside the allowance and only while the host has not served
the run; a sign of another kind is taken beside it, and the later one
counts. A proof still pending when the filter lets go of the table still
counts, once, inside that allowance.

Until the proof can be seen, a tick that would say "Garim is not running"
is withheld: no sample is delivered, and the buffer it did not send holds
the neutral frame. Only at the run's first look, once in a run, for at most
the freshness limit plus one tick interval from that look, never for a run
the host has served (a "starting" header, a host frame delivered, or a
lapped reader) or that has taken any sign or a stamp from the word, and
never under a header that says "stopping" (a proof seen then begins no
count). A host frame, the lapped reader's neutral frame and
a neutral tick go out as before. At 30 frames a second normally the first
tick alone is withheld; at one frame a second the first sample is the
second tick.

Stated limits. A Garim that runs and runs no loop (no camera, the chosen
camera not found, reader starts blocked, set-up not done) shows the neutral
frame for 10 s from the reader's first look, then the picture, and after a
wake 10 s of the neutral frame again (issue #1038). A proof that comes late
(no `Wake` event; a Pause long enough for the host to stop its loop; a host
slow to answer: the withheld stretch is 333 ms and the reader's next look
comes 250 ms after its first) leaves up to about 0.7 s of the picture before
the neutral frame. A camera change, a restart of Garim or a wake that takes
more than 10 s to the next frame or "starting" shows the picture until then.
A reader refused the readers table (below medium integrity) over a Garim
that has not fed it shows the picture from its open until "starting" or
frames. With no Garim at a reader's open the picture shows at once, also
after a wake (the macOS extension shows it after 10 s, since it cannot tell
whether a host is coming). A Garim that quits or is killed under a reader:
the neutral frame for 10 s from the last frame shown, then the picture (a
view still held shows the last frame again while it is fresh, up to the
freshness limit after the host's last publish, and each such tick is a
sign); its process gone, it gets that allowance and at most two more from gaps (one
for its last frame, one for a beat after the reader's last look); a host
frozen while "starting" gets one in a run (a Pause and Run begins a new
run). A loop restarted within one tick gives no new sign; the count runs
from the earlier one. A consumer that blocks for more than a second in
every call over a Garim that runs and feeds nothing sees the neutral frame
for as long as that lasts. Pause and Run begin a new run with a new first
look: if the host has gone to rest meanwhile, the consumer may keep the
last host frame of the run before for up to the freshness limit plus one
tick more.

No switch but the call. The shipped filter makes no call to the step, so
no value, no setting and no build option turns a start on; with no value
of Garim's to write, the call is the switch, and every installation would
start the host from the moment it exists. There is no seam in any build:
the tests pass their own registry key, facts, drive lookup and submitter
to the same functions.

What is tested where:

- `host_start_test`, pure: the rows (each alone, in order, nothing read
  after the first refusal), the pacing word, the command line and
  directory, the per-run step with fakes.
- `host_start_test`, system: the registry reader on test keys (in HKCU, and
  in HKLM's 64-bit view for the x86 build; a value with an embedded NUL is
  cut at it and judged on what precedes it); the drive lookup with a fake
  (network, removable, fixed) and the product's own on the system drive;
  the token readers on tokens the test builds (restricted, low,
  LUA-filtered, an AppContainer child) and on its own; real starts of
  `start_child`, copied as `%TEMP%\garim-start-<pid>\garim-app.exe`, which
  reports its command line, environment, inherited handle, standard
  handles, parent, error mode, priority class, directory and job; a start
  from inside a job without breakaway and from inside a kill-on-close job,
  through `start_job_helper`; a failed start clearing the word, also through
  the thread pool. Every reader's value for the runner is printed on every
  run. CI sets `GARIM_TEST_EXPECT_INTEGRITY` from `whoami /groups`; with
  `CI` set, a missing variable, no shell window, an AppContainer that
  cannot be made, an HKLM key that cannot be written or a job that allows
  no breakaway fails the test instead of skipping it.
- `host_start_test`, the installed layout: the text rule on its own
  (accepted, case, other places, other spellings, the file part, Windows'
  text, a host path that does not fit); `ProgramFilesDir` as the product
  reads it, equal to `%ProgramW6432%` (else `%ProgramFiles%`) and, in a
  WOW64 process, not the 32-bit view's; and the whole read from
  `garim-start-probe.dll`, a DLL with the filter's code and one export,
  copied as `%TEMP%\garim-probe-<pid>\pf\Garim\filters\`, with a test
  key in HKLM's 64-bit view standing for Windows' value: accepted with the
  value in lower case and the probe loaded by its path in upper case (the
  module path Windows reports is printed), with a trailing backslash; refused
  for a sibling folder, with the environment's Program Files variables
  naming the probe's folder, and with a drive lookup that says "not fixed".
  A run killed from outside leaves the test key
  `HKLM\SOFTWARE\GarimTest-<pid>-probe` (one value, a path under the
  temporary directory) and the tree under `%TEMP%`: the next run removes
  the tree, and the key stays until it is removed by hand, as the HKLM
  test key of the 64-bit view test does (a test key is deleted only by
  the test that made it, when it returns).
- `host_start_test`, the product's own step, on every machine: the test's
  image is not under Program Files, so it refuses (`NoPath`, or the
  refusal of this process's token), submits nothing, leaves the word at
  zero, and a second step inside the gap is "not yet" and leaves the
  process's handle count as it was. It is the only test that uses the
  module's process-wide pacing word. A start through the product's own
  step is not run by any test until the call is added (one of ADR-0019's
  conditions); `start_step` with fakes, `submit_start` and the real starts
  above stand for it, and `installer_scripts.tests.ps1` holds the three
  product functions' bodies to their expected text.
- `frame_source_test`: when a run wants a start, and what decides it
  (absence, served, decided, a new run); `frame_reader_test`: which
  placeholder, over the wait state and the word.
- Printed, not asserted, outside the guest: the registry-virtualization
  reader (a token with virtualization enabled cannot be built by a test);
  the guest asserts it in a process started with such a token
  (`host_start_test --expect-virtualized`).
- Where the rows are read. The hosted CI runners `windows-latest` and
  `windows-11-arm` are a logged-on desktop (session 2, a shell window, in a
  job that kills on close and allows breakaway) with account control off:
  high integrity, elevation type Default, the session's user; no row
  refuses there, and the Full type and a filtered medium token are not
  present. The third hosted runner, `windows-2022` (Windows Server 2022,
  x64), runs the same tests with `CI` set; its session, shell window, job,
  integrity and account control have not been read there, so the
  description above is not claimed for it. The test guest runs the tests
  over SSH in session 0 (no shell window: the session row, and the
  shell-less "another user"), and on a
  logged-on desktop through an interactive scheduled task: as a standard
  user (medium, elevation type Default, the session's user, no
  refusal; a copy with virtualization enabled refuses at that row), and as
  an administrator with account control on, at run level Limited (medium,
  the Limited type, the session's user, no refusal) and Highest (high, the
  Full type, refused). A real consumer's graph starting a real host is not
  run. The DLL reference a start in flight holds is not tested: a test
  executable links the filter's code statically, so the pinned module
  would be the test's own image, and Windows has no public count of a
  module's references.

`start_child` imports kernel32 alone, so it starts on `winsta0\Default` from
a process in session 0 (the guest's SSH runs), which has no window station
of its own to give it. `host_start_test` finds `start_child.exe` and
`start_job_helper.exe` beside its own image, so the three can be copied
elsewhere together and run there.

## Behaviour and where it comes from

- Written from Microsoft's DirectShow documentation, not the base classes.
  Three functions are adapted from libdshowcapture (LGPL-2.1-or-later, see
  `THIRD_PARTY.md`; the upstream notice is repeated in the two source files,
  with the date of the adaptation):
  the `VIDEO_STREAM_CONFIG_CAPS` filling (with a 1 s maximum interval), the
  `IKsPropertySet::Get` pin-category answer and `QuerySupported`. Garim
  takes the adapted code under version 3 of that licence, as its "any later
  version" allows, and conveys it in the GPL-3.0-or-later filter with none
  of version 3's additional permissions; the two texts are
  `platform/windows/LICENSES/LGPL-2.1-or-later.txt` and
  `platform/windows/LICENSES/LGPL-3.0-or-later.txt`, installed under
  `licenses\` by those file names.
- Live source, as Microsoft's "Filter States" page describes it: no sample
  while paused, `GetState` answers `VFW_S_CANT_CUE`. The streaming thread
  exists from the first Run to Stop; a filter that is loaded but not run has
  no thread. Pause does not join the thread; Stop sets the state, wakes the
  thread and decommits the allocator while holding the filter's lock, then
  joins (the order of the base classes' `CSourceStream::Inactive`); under
  the lock, so that a stop from inside `Receive` followed at once by a Run
  from another thread cannot wake or decommit that new run. Called from
  inside `Receive`, on the
  streaming thread itself, Stop does not join: the thread ends after that
  `Receive` returns, keeping the filter and the DLL loaded until it has
  left their code (`FreeLibraryAndExitThread`).
- The streaming thread joins the multithreaded COM apartment, as the base
  classes' `CAMThread` does.
- A deadline missed by more than one interval moves to now plus one
  interval (no burst); the frame index advances by the ticks missed.
- When the stream ends by itself (a sample smaller than the
  picture, or a failure from `Receive`), the graph is not notified (no
  `EC_ERRORABORT`): the picture simply stops. A later Run, also from Paused,
  starts a new streaming thread.
- A media type that the consumer's allocator attaches to a sample
  (`IMediaSample::GetMediaType`) is not acted on: the sample is filled in
  the negotiated format and the attached type is left on it. What is
  unclear:
  Microsoft's "QueryAccept (Upstream)" lets a renderer with its own
  allocator propose a format by attaching a type to the sample the upstream
  filter gets from `GetBuffer` ("The downstream filter must attach a media
  type to the sample that the upstream filter will obtain in its next call
  to IMemAllocator::GetBuffer"; "When the upstream filter delivers the
  sample, it should leave the media type attached to that sample"), after
  the downstream filter has called `QueryAccept` on the output pin. The
  sources read do not honour it, and they split on what they do with the
  type itself:
  - softcam (`src/baseclasses/source.cpp` L459-482, `amfilter.cpp`
    L2448-2458 at fa38d892) and UnityCapture (`Source/streams.cpp`
    L11697-11720, L8532-8542 at 3ed54c32): the base classes'
    `CSourceStream::DoBufferProcessingLoop` hands the sample from
    `GetDeliveryBuffer` (the allocator's `GetBuffer`, nothing more) to
    `FillBuffer`, which writes the connection's format
    (`src/softcamcore/DShowSoftcam.cpp` L407-420; `UnityCaptureFilter.cpp`
    L123-140) and leaves whatever type is attached;
  - libdshowcapture's output pin, on which OBS's virtual camera filter is
    built (`source/output-filter.cpp` L529-560 at c13d4b7b): never reads
    the sample's type, and sets its own only on the first sample after its
    format changed;
  - akvirtualcamera (`windows/dshow/BaseFilter/src/pin.cpp` L1192 at
    9cf77ae6): sets its own type on every sample, over whatever was
    attached.

  Garim follows the base classes (fill the negotiated format, leave the
  type): they are the reference implementation most cameras are built on,
  and setting a type on every sample would copy an `AM_MEDIA_TYPE` per tick
  (the base classes' `CMediaSample::SetMediaType` takes its copy with
  `CreateMediaType`, which allocates: softcam `src/baseclasses/amfilter.cpp`
  L3025-3054, `mtype.cpp` L371-383). Microsoft's rule differs, and
  Microsoft notes that it is "mainly a feature of video renderers" that
  decoders and transform filters must answer. Because the stream never
  switches, the pin's `QueryAccept` does not promise a switch while it
  streams (next point).
- `IPin::QueryAccept` answers by the allocator's commitment
  ([issue #175](https://github.com/ndotcom/garim/issues/175)). From just
  before `Commit` (the step out of Stopped) until after `Decommit` and the
  streaming thread's end (the stop that ended it; on the streaming thread
  itself, where there is no join, after `Decommit`), it answers `S_OK` only
  for the type of the stream that runs, else `S_FALSE`. While stopped,
  connected or not, it answers `S_OK` for any canonical type of the three
  formats (`validate_requested`). Microsoft's contract
  ([IPin::QueryAccept](https://learn.microsoft.com/en-us/windows/win32/api/strmif/nf-strmif-ipin-queryaccept)):
  "A return value of S_OK indicates that the pin will accept the media
  type, either on the next sample, or after a pin reconnection." While the
  allocator is committed there is no reconnection, and the next sample is
  the stream's format whatever is attached to it; while stopped, the pin
  can be reconnected with any of the three. Where this comes from
  (Windows-classic-samples 434f6002,
  `Samples/Win7Samples/multimedia/directshow/baseclasses/` unless named):
  - `CSourceStream::CheckMediaType` (`source.cpp` L258-270), which
    `CBasePin::QueryAccept` calls (`amfilter.cpp`), accepts only the one
    type its `GetMediaType` gives.
  - `CTransInPlaceOutputPin::CheckMediaType` (`transip.cpp` L920-943)
    answers `*pmt == m_mt` alone when
    `m_pTIPFilter->UsingDifferentAllocators() && !m_pFilter->IsStopped()`,
    because, in its comment, "it's too late to change the input allocator
    size"; otherwise it asks the upstream pin
    (`m_pInput->GetConnected()->QueryAccept(pmt)`). Its `CompleteConnect`
    then reconnects that upstream pin with the new type (`ReconnectPin`,
    L384-389). The Infinite Pin Tee does the same
    (`filters/inftee/inftee.cpp`: `CTeeOutputPin::CheckMediaType` asks
    `m_pTee->m_Input.m_Connected->QueryAccept(pmt)` at L1056,
    `CTeeOutputPin::CompleteConnect` calls `ReconnectPin` on that pin at
    L1155-1162). This is the "after a pin reconnection" of the contract, and
    why a connected but stopped pin stays lenient. Garim's strictness has
    the same reason as the in-place transform's: an allocator committed for
    the stream.
  - When the strict answer starts and ends: the base classes set the state
    after the pins' `Active` (`CBaseFilter::Pause`, `amfilter.cpp`
    L555-588: `Active`, hence `Commit`, then `m_State = State_Paused`), so
    a pin keyed on `IsStopped()` is lenient inside `Commit`; and after
    their `Inactive` (`CBaseFilter::Stop`, L512-547), which for a source
    decommits and then joins its thread (`CSourceStream::Inactive`,
    `source.cpp` L338-378), so it stays strict through `Decommit` and the
    join. Garim keeps that end (the count falls last in Stop: the order
    is kept by review, since a `Receive` asking while the join waits has no
    deterministic test) and is stricter inside `Commit` on purpose: an
    `S_OK` given there could not be followed by a reconnection.
  - softcam (`src/baseclasses/source.cpp` L258-270 at fa38d892; its stream
    does not override `CheckMediaType`) and UnityCapture
    (`Source/UnityCaptureFilter.cpp` L840-849 at 3ed54c32:
    `*pMediaType != m_mt ? E_INVALIDARG : S_OK`) are strict at all times,
    with one type each. Garim offers three, so it is lenient while stopped
    and departs from them there.
  - Lenient at all times: libdshowcapture's output pin, on which OBS's
    virtual camera is built, answers `S_OK` to every type
    (`source/output-filter.cpp` L225-230 at c13d4b7b); akvirtualcamera
    answers `S_OK` for any type in its list
    (`windows/dshow/BaseFilter/src/pin.cpp` L1038-1055 at 9cf77ae6). Both
    never read an attached type, the mismatch Garim's answer avoids.
  - The base classes' `CSourceStream::CheckMediaType` takes the filter's
    lock, a critical section, which the same thread may enter again from
    inside `Commit`. Garim's lock is an SRW lock, which it may not, and is
    held across `Commit`; so `QueryAccept` takes no lock and reads two
    atomics (the count of commitments, then the stream's entry and
    interval).

  What is compared, while strict: the type must validate as `Connect`
  would take it, to the stream's table entry and interval (an interval of
  0 read as the default, as at connection: a stream at 15 fps refuses 0),
  and its `rcSource` and `rcTarget` must each be empty or exactly
  `{0, 0, 1280, 720}` (a sub-rectangle asks for bytes the stream does not
  write; a rectangle of the picture's size but offset is refused too).
  "Empty" is Win32's `IsRectEmpty`, as Microsoft's own code reads it ("If
  rcTarget is empty, use the whole image." then `IsRectEmpty(&rcTarget)`,
  `Samples/Win7Samples/multimedia/WMP/Wizards/wmpwiz/templates/1033/dspplugin/sample_video.cpp`
  L2111-2112 at 434f6002; the base classes write "no rectangle" with
  `SetRectEmpty`, `baseclasses/winutil.cpp`). A renderer's stride request
  (a larger `biWidth`) is refused in every state.

  Not compared, by Garim's own call: in the format block `dwBitRate`,
  `dwBitErrorRate`, and of `bmiHeader` `biSize`, `biPlanes`, `biBitCount`,
  `biSizeImage`, `biXPelsPerMeter`, `biYPelsPerMeter`, `biClrUsed` and
  `biClrImportant`, and anything past the `VIDEOINFOHEADER` in a larger
  `cbFormat`; in the type, `bFixedSizeSamples`, `bTemporalCompression`,
  `lSampleSize` and `pUnk`. The base classes compare more:
  `CMediaType::operator==` (`baseclasses/mtype.cpp` L76-92) compares the
  three GUIDs, `cbFormat` and the whole format block with `memcmp` (it
  leaves out the sample-size and temporal-compression fields itself). What
  each pin read compares in `QueryAccept` where it would be strict:
  - the base classes: `CSourceStream::CheckMediaType` (`source.cpp`
    L258-270 at 434f6002) is `CMediaType::operator==` against its one
    type, the whole block;
  - softcam inherits that function (fa38d892);
  - UnityCapture: `*pMediaType != m_mt` (`UnityCaptureFilter.cpp`
    L840-849 at 3ed54c32), the same operator;
  - screen-capture-recorder, after `SetFormat`: `m_mt == *pMediaType`
    (`source_code/PushSourceDesktopAccessories.cpp`,
    `CPushPinDesktop::CheckMediaType` L72-78 at c89929db), the same
    operator;
  - `CTransInPlaceOutputPin::CheckMediaType` while not stopped:
    `*pmt == m_mt` (`transip.cpp` L925-930 at 434f6002), the same
    operator.

  The others compare less than Garim, so they admit such a type, and
  more besides:
  - libdshowcapture (OBS's virtual camera) answers `S_OK` to everything
    (`OutputPin::QueryAccept`, `source/output-filter.cpp` L225-230 at
    c13d4b7b);
  - akvirtualcamera's `QueryAccept` (`pin.cpp` L1038-1055) calls
    `EnumMediaTypes::contains` (`enummediatypes.cpp` L84-99), which uses
    `isEqualMediaType` with `exact` defaulting to false
    (`PlatformUtils/src/utils.h` L72-74, `utils.cpp` L707-746, at
    9cf77ae6): the three GUIDs and `biWidth` and `biHeight`, not the
    interval or the rectangles;
  - obs-virtual-cam's `CVCamStream::CheckMediaType`
    (`src/virtual-source/virtual-cam.cpp` L294-321 at 28fda816) checks the
    major type, format type, YUY2, an interval range and
    `ValidateResolution(biWidth, biHeight)`, whatever the state.

  So no strict pin read admits a type that differs in those fields; Garim
  admits it because Microsoft's contract is about the stream delivered,
  and these fields change no byte of a sample (the subtype,
  `biCompression`, the size and the rectangles fix the bytes, the interval
  their timing). Which consumer a stricter comparison would refuse is not
  observed: no consumer read sends such a type (a renderer echoing the
  connection's type with `biSizeImage` recomputed or `dwBitRate` filled in
  would be one). Which consumers call `QueryAccept` on the camera, and
  with what, is a hands-on row.

  Not checked: a renderer that asks while the filter is fully stopped and
  attaches the type only after a later run without reconnecting. Microsoft
  describes the attached type as one set on "the sample that the upstream
  filter will obtain in its next call to IMemAllocator::GetBuffer"
  ("QueryAccept (Upstream)"), which needs a committed allocator; no source
  read asks otherwise. What Zoom and Teams
  do with `QueryAccept` is not known.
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

## Installer

The setup program is `installer/garim.iss` (its README says how to build,
run and test it, the exit codes and the known limits). Releases build and
test it in the release workflow's job `windows-setup` (that README,
"Release builds"). Three scripts
prepare and check it; none builds anything.

A running Garim updates itself by starting Setup with `/GARIMUPDATE=` and
`/GARIMHOST=` in a silent run: Setup then refuses what it would refuse,
asks that Garim to close through the event it names, installs, and starts
Garim again with the outcome through Inno Setup's non-elevated first
process. When that mode exists, its order, tokens and limits, and the
Inno Setup versions the script accepts (6.7.1 to 6.7.4), are in
`installer/README.md`, "An update started by Garim". The test program
`tests/update_stand_in.cpp` (`garim-update-stand-in.exe`, built in every
tree beside the holders) stands in for Garim in its tests, and its child
for Garim's capture process.

- `scripts/package.ps1` stages the installation from built files: the host
  (`-HostExe`), `onnxruntime.dll` with its `LICENSE` and
  `ThirdPartyNotices.txt` (`-OnnxRuntime`, the directory
  `scripts/fetch_onnxruntime.py` extracts), the x86 and the native filter
  (`-Filters`), what `models/MANIFEST.toml` names (the manifest, and for
  each model its file, `LICENSE`, `NOTICE` if any and `MODEL_CARD.md`;
  nothing else under `models/`), and the licence texts under `licenses\`
  (the assets' and the models' at their repository paths; `LICENSE`,
  `THIRD_PARTY.md`, `THIRD_PARTY_LICENSES.html`, `LGPL-2.1-or-later.txt`
  and `LGPL-3.0-or-later.txt` directly under it; ONNX Runtime's under
  `onnxruntime\`; Inno Setup's under `inno-setup\` when a Setup program is
  compiled; `THIRD_PARTY_LICENSES.html` must have been generated first).
  It also writes `licenses\SOURCE.txt`, one line `<repository URL> <tag>`
  naming where this version's source is (`-SourceUrl`, required, and the
  tag `v<version>`). No file of
  Microsoft's C++ runtime is staged: the host must be built with the
  static C runtime (`+crt-static`), the filters already link theirs
  statically, and `onnxruntime.dll` needs the Microsoft C++ runtime
  installed on the machine, which the installer is to check. Relative
  paths are taken from PowerShell's current location.
  It runs the repository's `scripts/check_no_vc_runtime.ps1` on the host
  (under PowerShell 7, which packaging therefore needs, `-NoCompile` or
  not), which proves with `dumpbin` that the host imports no Visual C++
  runtime DLL, with `onnxruntime.dll` as the control that does.
  It then checks with `dumpbin` that every static and delay-loaded import of
  the host, `onnxruntime.dll` and the filters is staged beside the host or
  on a short measured list of Windows' own, printing which names of that
  list each binary used. The host may also import `crypt32.dll`,
  `bcrypt.dll` and `ws2_32.dll`, for the opt-in update check (ADR-0026);
  ONNX Runtime and the filters may not. It checks
  that the filters import no C++ runtime and that
  `onnxruntime.dll` imports none but the installed runtime's
  `vcruntime140.dll`, `vcruntime140_1.dll`, `msvcp140.dll` and
  `msvcp140_1.dll`. It reads each filter's imported functions
  (`dumpbin /imports`) and fails one that lists none, lists no
  `kernel32.dll` function, or imports a function that starts a process
  (a name beginning with `CreateProcess`, `ShellExecute`,
  `NtCreateProcess`, `ZwCreateProcess`, `NtCreateUserProcess`,
  `ZwCreateUserProcess` or `RtlCreateUserProcess`, or `WinExec`, from any
  module); `check_binaries.ps1` applies the same rule to the built
  filters, with `start_job_helper.exe` as the control, which must list a
  function that starts a process (the helper imports `CreateProcessW`).
  The rule rests on the linker dropping unreferenced functions: the step
  that would start the host is compiled into the same library. The
  filter's link states `/OPT:REF`; it takes effect in a Release build
  (`/O2` gives `/Gy`), which is what is built, checked and packaged; a
  Debug filter keeps the step's code and fails the rule. A `-TestHooks`
  package's `-ReplaceNative` file is copied in after the check and is not looked at. That check is a tripwire, not the guarantee: a library
  loaded at run time or reached through COM is not seen; what the code may
  use is held by the workspace's lint and dependency checks. The runtime
  version the installer requires is the linker version (major.minor)
  in `onnxruntime.dll`'s header; the script prints it and passes it to
  Inno Setup as two integers, `RuntimeMinMajor` and `RuntimeMinMinor`
  (`Get-IsccDefines` returns the whole list). A header that does not say
  14.40 or later (14 being the only major it knows) stops packaging: a
  person must look, since a header that under-reports would let the
  installer accept a runtime too old for ONNX Runtime. The stage goes to
  `<OutDir>\stage\Garim`, the list of its files to
  `<OutDir>\garim-<version>-windows-<arch>-setup.files.txt`. `-TestHooks`
  marks a test build: version `<x.y.z>-test`, names ending
  `-setup-testhooks` (so the list is `...-setup-testhooks.files.txt`), and
  a second line of `SOURCE.txt` says it is a test build. With `-TestHooks`,
  `-ReplaceNative <file>` puts that file in the stage in place of the
  native filter after every check (the installer's tests make
  registration fail that way); without `-TestHooks` it is refused.
  `-NoCompile` stops before Inno
  Setup is run, only checks the sentences (it writes no message include,
  which needs Inno Setup's language files), and the stage then has no Inno
  Setup licence file (`licenses\inno-setup\license.txt`); without it the
  script needs `installer\garim.iss` and `ISCC.exe`.
- `scripts/installer_messages.ps1` turns `i18n/<tag>/installer.ftl` into
  the Inno Setup include that carries Setup's languages: a `[Languages]`
  entry for each directory whose tag Inno Setup ships an official file for
  (its table `$InstallerLanguages`; the tags of `$EnglishInSetup` get
  English), `[CustomMessages]` lines for each, and the `[Messages]` lines
  for Inno Setup's own registration error and its message for a machine it
  refuses (`WindowsVersionNotSupported`, replaced by the sentence for each
  architecture), since `[Messages]` takes no `{cm:...}`. It accepts only
  one-line `key = text` messages (no attribute, no control character, no
  percent sign, and no placeable except one `{ $names }` in each of
  `installer-in-use-named` and `installer-in-use-named-more`, written as
  Inno Setup's `%1`) and exactly the keys of its table, in every language
  directory; anything else is an error naming the file and line. Given
  only `-I18nDir` it checks and writes nothing; with `-InnoDir` (the
  directory of `ISCC.exe`) and `-Out` it also checks the installed Inno
  Setup's language files against its tables and writes the include
  (`installer/README.md`, "Languages").
- `scripts/check_install.ps1 -Mode Installed|Absent|Unchanged` checks the
  machine after Setup or the uninstaller: the installed files against the
  list `package.ps1` wrote, the registration of both registry views, the
  uninstall entry, the Start-menu entry, the directory's access rules, or
  that nothing is left; `Unchanged` compares with a snapshot it wrote on
  its first call.

```powershell
scripts/package.ps1 -Arch x64 -Version 0.1.0 -HostExe <garim-app.exe> `
    -OnnxRuntime <dir> -Filters <dir> -OutDir <dir> -SourceUrl <https://...> -NoCompile
```

Their tests need no Visual Studio, `dumpbin` or Inno Setup (they also read
`installer/garim.iss` as text). They have been run under Windows
PowerShell 5.1 and PowerShell 7. Exit 1 if any test fails:

```powershell
powershell.exe -NoProfile -File scripts\tests\installer_scripts.tests.ps1
pwsh -NoProfile -File scripts\tests\installer_scripts.tests.ps1
```

## Messages

The filter writes development lines through `OutputDebugStringW`, prefixed
`garim-camera:` (visible only to a debugger; no file, nothing sent):
registration results, format accepted or refused, connection, stream start
and stop with the number of skipped ticks, and failing HRESULTs. Never a
line per frame and never pixel data. The probe and `load_dll` print counters,
timings and HRESULTs only; they are development tools and are not translated.

## ADR-0021's confirmation tests

| ADR-0021 test | Here |
| --- | --- |
| `a_slot_being_written_when_the_copy_starts_is_not_delivered` | `frame_reader_test` |
| `a_frame_changed_during_the_copy_is_not_delivered` | `frame_reader_test` |
| `a_tick_whose_two_tries_fail_delivers_nothing` | `frame_reader_test` |
| `a_frame_older_than_the_limit_gives_the_placeholder` | `frame_reader_test` |
| `a_stamp_in_the_future_is_discarded` | `section_check_test` |
| `a_section_of_another_layout_is_refused` | `section_check_test` (and `the_seed_verdicts_hold`) |
| `a_section_owned_by_someone_else_or_labelled_low_is_refused` | `frame_source_test` |
| `the_filter_cannot_map_frames_for_writing` | `frame_source_test` |
| `a_host_restarted_while_readers_stream_feeds_them_again` | the probe's pass of that name (all three objects); also `frame_source_test`'s `a_new_hosts_section_is_picked_up_without_the_consumer_doing_anything` and `a_host_restarted_while_readers_stream_is_counted_in_its_new_table`, and the probe's `run-after-pause-reads-again` |
| `a_paused_graph_does_not_keep_a_new_host_out` | the probe's pass of that name (all three objects), and `pause-lets-go` and `stop-lets-go` (`Frames`) |
| `a_host_started_below_medium_exits_before_the_instance_check` | `garim-app`: `start.rs`'s test of that name (a start refused below medium exits with 1 and opens no window) and `main.rs`'s `the_lock_is_not_tried_below_medium` (the refusal comes before the lock is tried) |
| `a_filter_below_medium_starts_no_host` | `host_start_test` |
| `a_killed_readers_record_is_freed_and_a_slow_reader_claims_again` | in two parts (ADR-0021's amendment): the probe's `a_killed_readers_record_is_freed`, and `reader_record_test`'s `a_freed_record_is_claimed_anew_with_wake`; a slow reader is not freed in a graph, which the probe's `a_graph_at_one_frame_a_second_is_never_freed` asserts |
| the test graph in CI that reads frames a test host writes | the `windows-dshow` job's "graph with the test host": x64 and x86 on Intel (`windows-latest`) and on `windows-2022`; ARM64, x64 (ARM64EC in the Arm64X DLL) and x86 emulated on ARM |

## What was shown

On the Windows 11 on ARM guest (Visual Studio Build Tools 17.14, MSVC
14.44, CMake 3.31.6), 2026-11-30: the four trees build without warnings; the
unit tests pass as ARM64, x64 and x86; `check_binaries.ps1` passes (as it stood that day, before its rule on imported functions); `load_dll` passes for the Arm64X DLL
from an ARM64 and an x64 process and for the x64 and x86 DLLs; the probe
exits 0 as ARM64 and x64 (both reading the Arm64X DLL) and x86, and as x64
with the x64 DLL registered in place of the Arm64X one. The browser, Zoom,
two-reader, idle-CPU and churn rows are recorded with the lane's results.

On the same guest, 2026-12-02, with the filter reading the section: the four
trees build without warnings; the unit tests pass as ARM64, x64 and x86 (9
programs each); with the Arm64X and x86 DLLs registered, the probe's
`--host-frames 60` passes (every host-mode pass) and `--placeholder` passes
as ARM64, x64 and x86, each with and without `--report-timing`. Earlier the
same day the x86 `--placeholder` run without the flag had failed the bound
of one skipped tick per hundred frames in some passes, as had main's filter
at 4080c49 run as x86 then (tick lag up to 335 ms); a tick that finds no
section costs a median of 0.2 ms as x86.

On the same guest, 2026-12-02, with the filter keeping its record in the
readers table: the four trees build without warnings; the unit tests pass
as ARM64, x64 and x86 (10 programs each); with the Arm64X and x86 DLLs
registered, every host-mode pass, the readers-table passes among them,
passes as ARM64, x64 and x86 with `--report-timing`, and `--placeholder`
passes as all three with it. Without `--report-timing` the timing checks
(skipped ticks, a placeholder between host frames) and, now and then,
`pause-lets-go` and `run-after-pause-reads-again` ("the name went with the
host 0") failed in some runs, mostly as x86; main's filter at 6f5dd1a, run
as x86 in alternation with this one under the same load, failed the same
checks, and a second round of this filter passed every pass without the
flag. One beat costs, as ARM64, x64 and x86 readers (median, 2000 beats):
0.04, 0.08 and 0.08 µs while holding; 31, 35 and 46 µs while let go (open
both objects, read their owners and labels, map 288 bytes, compare, close).
Over 60 s an ARM64 reader at 30 and at 1 frame per second was counted
`max=1`, then `last=0` after Stop, with `frees=0`.
