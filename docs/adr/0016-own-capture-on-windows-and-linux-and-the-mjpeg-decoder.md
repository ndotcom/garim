---
status: "accepted"
date: 2026-11-30
decision-makers: [project owner]
consulted: [spike S3 (#25, #28, #31), roadmap track A6, ADR-0008, ADR-0013, rust.md, licensing.md]
informed: [contributors]
---

# Capture on Windows and Linux is Garim's own code; Motion-JPEG is decoded by the system where it can be and by zune-jpeg on Linux

## Context and Problem Statement

ADR-0008 kept `nokhwa` on a system only if spike S3 showed it working
there; ADR-0013 moved macOS to code of our own. S3 has now measured the
rest. On Windows the process dies with an access violation whenever the
camera is dropped. On Linux it passes, but a frame comes as the whole
mapped buffer, so a Motion-JPEG frame's length is lost. On both, a wait
for a frame has no timeout and the device is held after `stop`. Track A6
also starts with an ADR on the Motion-JPEG decoder and pixel conversion:
common webcams give 1280x720 at 30 fps only as Motion-JPEG.

## Decision Drivers

- No abort, a timeout that becomes the neutral frame, release within a
  second (ADR-0008); no allocation per frame where that can be had;
  allowed licences, crates.io only, no more C tooling than today.

## Considered Options

Capture: (1) own backends on both; (2) own on Windows, nokhwa on Linux;
(3) a fork of nokhwa; (4) another capture crate. Decoder: (A) the system
where it decodes, `zune-jpeg` elsewhere; (B) `zune-jpeg` everywhere;
(C) libjpeg-turbo through `turbojpeg`.

## Decision Outcome

Chosen: 1 and A, on ADR-0013's trait; macOS is built first and fixes it.

- **Windows.** A module of `garim-capture` on Microsoft's `windows` crate
  (MIT OR Apache-2.0): a Media Foundation source reader. It takes an
  uncompressed native type (NV12, YUY2) at the wanted size and rate when
  there is one: in S3 the system offered this webcam's 1280x720 as NV12
  at 30 and 60 fps (Chromium: such NV12 "is usually just an unpacked
  MJPG"). Only for a size offered as Motion-JPEG alone does it leave the
  reader's converters on and ask for a decoded type, as OpenCV's backend
  does; nokhwa switches them off. Hardware transforms: A6 measures.
- **Linux.** A module on the `linuxvideo` crate (0BSD): memory-mapped
  streaming, each frame cut to the length the driver reports (as
  Chromium, OBS and libwebrtc do), a wait with a timeout, no panic on
  drop, no `bindgen` (the build stops needing libclang). `v4l`, under
  nokhwa, panics on drop and on values it does not know. `linuxvideo`
  (one author; no user of it was found) can panic on what a driver
  returns, so the backend cuts frames from its raw buffer with its own
  bounds check and makes the format and string queries itself on `uoctl`.
  Direct V4L2 matches the driver side (B3); the portal can follow.
- **Motion-JPEG on Linux** is decoded inside the backend, before the
  trait, by `zune-jpeg` (MIT OR Apache-2.0 OR Zlib, pure Rust, pinned),
  straight to BGRA, as measured (RGBA if the type freeze chooses it); its
  YCbCr output is interleaved, which `yuv` does not take.
  - Published `zune-jpeg` supplies missing Huffman tables only for frames
    with an `AVI1` marker, filling the empty table slots as libjpeg-turbo
    does in its decoder. The backend therefore inserts that nine-byte
    `APP0` segment after the start-of-image marker of every frame, in a
    reused buffer, and parses nothing (maintainer, 2026-12-01; this
    replaces inserting the tables themselves, and with it the fuzz
    target that parsing device bytes would have needed).
  - It allocates on every frame (17 allocations, 142 kB at 1280x720,
    measured), as every candidate does. **The maintainer is asked to
    approve this as the hot path's one exception**, on Linux, inside the
    backend, replacing the one ADR-0008 recorded for nokhwa.
- **Pixel conversion** of uncompressed frames everywhere: the `yuv` crate
  (BSD-3-Clause OR Apache-2.0, pure Rust, writes into the caller's buffer).
- **nokhwa leaves the workspace** with the macOS backend; S3's runners
  then run an example on the trait. Until a system's backend lands,
  opening a camera there is an error, which is the neutral frame.
- **Accepting this ADR** approves the dependencies `windows` (only the
  features used), `linuxvideo` with `uoctl`, `zune-jpeg` and `yuv`, and
  amends ADR-0008 and ADR-0013 (nokhwa is the backend nowhere), the
  roadmap's A6 text and the hot-path sentence in `CLAUDE.md` and `rust.md`.

### Consequences

- Good, because one set of rules holds on three systems, Windows needs no
  decoder, and the Linux build loses libclang.
- Bad, because Garim owns three backends with two cameras and two guests
  to test on, and the Linux Motion-JPEG path allocates per frame.
- License consequence: four crates, all on the allow list. `turbojpeg`
  would bring IJG terms that its declared licence does not show.

### Confirmation

A6's tests through the trait ("camera returns nothing", "camera errors or
times out" end in the neutral frame); frames without Huffman tables and
with padding decode, from synthetic data, with the fuzz target; S3's
runners on the new backends against ADR-0008's criteria, the drop on
Windows included; the allocation harness; `cargo deny check`.

## Pros and Cons of the Options

- **(2)** Least work now, but two code paths, and Linux keeps the lost
  length, the missing timeout and the device held after stop.
- **(3)** No git dependencies; the faults are in each backend's design.
- **(4)** `cameras`, `shiguredo_video_device` and `ccap-rs`, read for
  both systems: none sets rate with format, keeps the native format and
  has a timeout; two need a C or C++ build.
- **(B)** Decodes on Windows what the system decodes already, and brings
  the allocation exception to every system.
- **(C)** Chromium on Linux and libwebrtc use libjpeg-turbo; it decodes
  frames without tables and is faster (2.4 ms against 4.0 ms to BGRA at
  1280x720 on an Apple M1). But IJG is not on the allow list, and the
  build needs CMake and, on x86, NASM.

## More Information

- S3: `docs/roadmap.md` section 9. Sources with lines, in
  `research_notes/가림 캠 필터 공개코드 조사/`:
  `mjpeg_decoders_and_conversion.md`,
  `capture_crates_on_windows_and_linux.md`.
- Not verified: Media Foundation's decoding cost; Windows N without the
  Media Feature Pack (opening should fail: neutral frame); whether webcams
  send `AVI1`; x86 decode time. `zune-jpeg` 0.5.15: open issue 496.

## Amendment, 2026-12-01 (maintainer)

On Windows the three Media Foundation libraries (`mf.dll`, `mfplat.dll`,
`mfreadwrite.dll`) are delay-loaded, and the backend checks that they
load from the system directory before its first call; without them
(Windows N without the Media Feature Pack, a server without the
feature) listing and opening fail (`capture(Other)`, fatal; amended on
2026-12-02, the listing used to answer an empty list), so the host starts
and shows the neutral frame, as this ADR expects. Chromium does this
(`media/base/win/BUILD.gn`, `mf_initializer.cc`). Load-time imports, the
`windows` crate's default, would keep the process from starting. The
linker arguments are set by the build scripts of the packages whose
binaries link the backend (`garim-capture`, `garim-app`), not in
`.cargo/config.toml`: a `RUSTFLAGS` variable in the environment, which
CI sets, replaces the configuration file's flags, and would silently
drop them. CI installs the Media Foundation feature on its server
runners.

## Amendment, 2026-12-01 (maintainer): Linux streams through its own V4L2 calls

The Linux backend does not use the `linuxvideo` crate. Read at 0.3.5,
it cannot do what this ADR asks of the backend: a dequeued frame's
length (`bytesused`) is reachable only through a slice that panics when
the driver reports more than the buffer holds (`stream.rs` L331; the
crate's open issue 2 asks for the accessor), the buffer index is not
exposed and an index out of range panics inside the crate (L226),
frame-size and interval queries panic on values a driver controls, two
buffers are always requested, and its drop makes no `REQBUFS(0)`.
The backend makes the V4L2 calls itself: ioctls declared with `uoctl`
(0BSD, as this ADR already names), and `poll`, `mmap`, `munmap`, `open`
and the clock through `libc` (MIT OR Apache-2.0, already in the
dependency tree), which becomes a direct dependency of `garim-capture`
on Linux. Every value a driver returns is checked by Garim's own code,
and the whole streaming loop is tested against a scripted
implementation of those calls, as Chromium tests its V4L2 capture
(`fake_v4l2_impl.cc`). `linuxvideo`'s source (0BSD) may be read for the
structures and ioctl numbers; nothing is copied without the notice the
licence asks for. The dependencies this ADR approves for Linux are now
`uoctl`, `libc`, `zune-jpeg` and `yuv`.

## Amendment, 2026-12-01 (maintainer): `windows-core` as a direct dependency

The Windows backend implements `IMFSourceReaderCallback` with the
`windows` crate's `implement` macro. The macro's expansion names
`::windows_core::…`, so it compiles only when `windows-core` is a
direct dependency (with `windows` alone: `E0433: cannot find
windows_core`). `windows-core` (MIT OR Apache-2.0, the same
repository and release as `windows`, already in `Cargo.lock` at the
same version) becomes a direct dependency of `garim-capture` on
Windows. The other route, a hand-written COM vtable, would add
`unsafe` code for no gain.

## Amendment, 2026-12-01 (maintainer): the Linux backend's wake pipe

The capture thread waits in `poll` on the device and on a pipe made
with `pipe2(O_CLOEXEC | O_NONBLOCK)` (through `libc`), which the
camera's drop writes to. Both ends stay in this process, the pipe is
never inherited, and it carries one byte and no frame data: an
in-process wake-up, not inter-process communication, so ADR-0010's
list of IPC forms does not apply to it.

## Amendment, 2026-12-01 (maintainer): the Windows reader keeps its converters on

The decision above lets the source reader's converters stay on "only
for a size offered as Motion-JPEG alone". That cannot be built: the
attribute that switches them off (`MF_READWRITE_DISABLE_CONVERTERS`)
is read when the reader is created, and the format is chosen from the
native types the reader lists afterwards. The reader is therefore
created with converters on, its default, as OpenCV's Media Foundation
backend, Chromium and Qt create theirs. For an uncompressed mode the
backend sets the camera's native type itself, so no converter is
inserted; after every `SetCurrentMediaType` it reads the current type
back and refuses a subtype or size other than the one it chose
(`FormatNotOffered`), which is what the earlier sentence was for: no
conversion the backend did not ask for. GStreamer creates its reader
with converters off always, which would rule out the Motion-JPEG
route; listing formats from the source's presentation descriptor
before any reader exists (Microsoft Learn, "How to Set the Video
Capture Format") would keep the earlier sentence at the cost of a
second listing path no project read uses.

## Amendment, 2026-12-02: the Windows drop and close when the camera can reopen

Wording entered on the maintainer's word of 2026-12-02 to proceed, to be
reviewed; the choice below was made by the coordinator that day and is
theirs to change.

"Release within a second" (ADR-0008) holds for the Windows backend's drop
with two stated exceptions, both in what happens to the DEVICE and never
in the picture: when the drop returns no further frame is published, in
every case.

- **A drop while a reopen's call is in flight.** The drop still returns
  within its second. A reopen does not begin a step once it has seen the
  drop's flag (it looks before the drain, before the look-up and the
  activation, after the activation, and before the first sample request;
  a drop that lands between a look and the step it guards lets that one
  step begin, and the close takes down what it finds); so only a call
  already in flight can outlive the drop: the drain (up to the
  flush bound, ten seconds) or the device's activation, a system call that
  cannot be cancelled. A device whose activation returns after the drop is
  shut down at once: no reader is made, no sample requested. What a user
  can notice: after a stop that closely follows "try again", the camera's
  light can stay on for up to the flush bound, or until the activation
  returns. This is Garim's own choice against the two projects that
  restart a camera, whose stop waits behind a running restart with no
  bound (Chromium: `StopAndDeAllocate` L1657 and the restart in
  `ProcessEventError` L2611-2685, posted to the main sequence by `OnEvent`
  L2596-2601, `video_capture_device_mf_win.cc` at 7d89ae6; Qt:
  `reactivate()` is `setActive(false); setActive(true)`,
  `qwindowsmediadevicesession.cpp` L82-90 at 9bb9307): what the invariants
  need at a stop is that the picture stops, and waiting would make stopping
  the loop hang for that long whenever "try again" was pressed just before.
- **An owner thread that cannot finish.** A flush that never comes, or a
  callback that never returns, leaks the reader, the source, the
  activation and the open guard, in a close as before and now also in a
  reopen's drain; the camera is then unusable and a new open answers
  "busy" until Garim restarts. Nothing is shut down under a reader that
  may still call back.

The close itself changes with this: after a flush that was accepted, and
after one that was refused with no read outstanding, it waits inside the
same flush bound until no callback of the session is running, and leaks
if that does not come. (The close used to release as soon as the flush
had completed, and to leak at once when a refused flush found a callback
running.) A user could notice a stop that takes up to the
flush bound longer in that case. No project read waits for a flush at all
(Chromium's stop does not wait; Qt and OpenCV never flush; OBS and Qt tear
down and create again without looking), so both rules are Garim's own.

Hands-on rows, on a real camera: the light after a stop that follows a
reopen request; an activation held past the drop making no reader; the
order of the shut-downs after a failed rebuild.
