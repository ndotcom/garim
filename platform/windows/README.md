# Garim Camera for Windows: the DirectShow filter

A DirectShow source filter, "Garim Camera", that any DirectShow consumer can
list and read: 1280x720 in I420, YUY2 or NV12, at 30 frames per second by
default (a consumer may ask for down to 1 per second). It reads the frames
the Garim host writes into its shared section (ADR-0021), converts each to
the negotiated format, and sends a placeholder when it has no fresh frame
(below). It opens no camera, uses no network, writes no file and starts no
process. The readers table and `Wake`, starting the host, the product CLSID
and the registration check are not here yet (lane B2), nor the forwarder
form of Arm64X and the two-CLSID listing check of ADR-0009.

Three DLLs share one CLSID, `{BD570375-D715-4A48-BE3A-45C3C14A4FC7}`, which is
a development CLSID (the product filter takes a new one):
`garim-camera-x86.dll` (32-bit consumers, registered in the 32-bit registry
view), `garim-camera-x64.dll` (Intel and AMD) and `garim-camera-arm64x.dll`
(Windows 11 on ARM: ARM64 code for native consumers and ARM64EC code for
emulated x64 consumers in one image, ADR-0009).

## Layout

| Path | What |
| --- | --- |
| `CMakeLists.txt`, `cmake/arm64x.cmake` | one tree per architecture; the Arm64X image from an ARM64 tree and an ARM64EC tree |
| `src/` | the filter: `filter.*` (filter, pin, states, streaming thread), `frame_source.*` (open, trust, map and let go of the host's section), `frame_reader.*` (one tick's read: the sequence checks, freshness, which placeholder), `section_check.*` (the header verdict, freshness arithmetic), `convert.*` (BGRA to the three formats, the neutral fill), `media_types.*` (format table, validation), `enums.*`, `module.cpp` (object count, class factory, exports), `registration.*`, `identity.h`, `com_util.h` (RAII owners, `debug_log`) |
| `probe/` | `garim-camera-probe`, the test program, and its sink filter (also used by the unit tests) |
| `tests/` | unit tests (one executable per file, `CHECK` from `check.h`, run by CTest; `test_section.h` writes test sections as the host does) and `load_dll` |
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

## The transport header

`src/garim_transport.h` is the layout of the transport of ADR-0021 (the
frames section, its slots, the readers table, their constants and the
objects' names), generated from `crates/garim-vcam/src/windows/layout.rs`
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

## Frames from the host

What the filter does on each tick (`frame_source.*`, `frame_reader.*`; the
rules are ADR-0021's and ADR-0012 rule 1's):

- It opens `Local\GarimCamera.1.Frames` read only (`FILE_MAP_READ |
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
  host said "starting" in this run and the start-up allowance has not
  ended, "Garim is not running" otherwise. A reader whose slot keeps being
  overwritten while the published value moves gets the neutral frame. Until
  the drawing of issue #163 exists the not-running picture is the neutral
  frame (`garim-core`'s neutral BGRA, converted), and the allowance
  (`kStartAllowanceMs`) is not measured.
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

The driver code holds no user-visible text; the not-running picture, made
from the fluent strings by lane A4, is issue #163.

## The probe

`garim-camera-probe [--placeholder | --host-frames N --host-exe <exe>]
[--report-timing] [--frames N] [--list]` (default 300 frames) lists the
video input devices and picks "Garim Camera". With `--placeholder` (the
default, no host running) it runs these passes, one line each with counters
and timings, and every sample must be the neutral frame:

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
| `host i420`, `host yuy2`, `host nv12` | the graph run from Stopped: N frames of the host's pattern, its 16-bit index taking at least two values and never going back, nothing but the pattern and the neutral frame |
| `host new-media-type` | the same while every sample from the sink's allocator carries a media type of another format: the samples are filled in the negotiated format |
| `pause-lets-go` | paused against a sink that blocks in `Receive`: the section's name goes when the host exits, so the paused filter holds nothing |
| `stop-lets-go` | the sink holds a `Receive` and `Stop`, on another thread, waits for it: the name goes meanwhile |
| `stream-ends-lets-go` | `Receive` fails at the fifth sample: the graph still runs, the name goes with the host |
| `run-after-pause-reads-again` | paused, the first host goes; a new host's frames arrive after Run |
| `stop-in-receive-then-run` | ten times: the sink calls `Stop` from inside `Receive`, the probe calls Run at once on its own thread, and host frames follow |

Which checks depend on the machine's scheduling: in a streamed pass, at
most one skipped tick per hundred frames (rounded up), a median interval
within 10 % of the interval, start times no more than one interval ahead of
and 1 s behind stream time; `pause-stop` and `receive-fail`'s Stop within
1 s; no jumped tick after `stop-in-receive`'s Run; no placeholder between two
host frames. With `--report-timing` these are printed and do not fail a
pass; CI passes it, since hosted runners and emulated readers do not keep a
steady cadence. Without it (the guest runs) they fail as above. Everything
else holds in both: N frames within 20 s, the right size, every sample the
neutral frame or the host's pattern as the mode expects, no repeated tick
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
  decoders and transform filters must answer. The pin's `QueryAccept`
  answers `S_OK` for any canonical type of the three formats, so a renderer
  that asks and then attaches another format gets the negotiated one:
  [issue #175](https://github.com/ndotcom/garim/issues/175).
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
| `a_host_restarted_while_readers_stream_feeds_them_again` | the frames half here: `frame_source_test`'s `a_new_hosts_section_is_picked_up_without_the_consumer_doing_anything` and the probe's `run-after-pause-reads-again`; the readers and `Wake` half later: the readers table |
| `a_paused_graph_does_not_keep_a_new_host_out` | the frames half here: the probe's `pause-lets-go` and `stop-lets-go`; the readers and `Wake` half later: the readers table |
| `a_host_started_below_medium_exits_before_the_instance_check` | later: starting the host |
| `a_filter_below_medium_starts_no_host` | later: starting the host |
| `a_killed_readers_record_is_freed_and_a_slow_reader_claims_again` | later: the readers table |
| the test graph in CI that reads frames a test host writes | the `windows-dshow` job's "graph with the test host": x64 and x86 on Intel; ARM64, x64 (ARM64EC in the Arm64X DLL) and x86 emulated on ARM |

## What was shown

On the Windows 11 on ARM guest (Visual Studio Build Tools 17.14, MSVC
14.44, CMake 3.31.6), 2026-11-30: the four trees build without warnings; the
unit tests pass as ARM64, x64 and x86; `check_binaries.ps1` passes; `load_dll` passes for the Arm64X DLL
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
