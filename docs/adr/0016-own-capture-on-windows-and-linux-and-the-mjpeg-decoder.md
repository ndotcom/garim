---
status: "proposed"
date: 2026-11-30
decision-makers: [project owner]
consulted: [spike S3 (#25, #28, #31), roadmap track A6, ADR-0008, ADR-0013, rust.md, licensing.md]
informed: [contributors]
---

# Capture on Windows and Linux is Garim's own code; Motion-JPEG is decoded by the system where it can be and by zune-jpeg on Linux

## Context and Problem Statement

ADR-0008 kept `nokhwa` on a system only if spike S3 showed it working
there, and ADR-0013 already moved macOS to code of our own. S3 has now
measured the other two. On Windows the process dies with an access
violation whenever the camera is dropped. On Linux it passes, but hands
out every frame as the whole mapped buffer, so a Motion-JPEG frame's
length is lost. On both, waiting for a frame has no timeout and the
device is held after `stop`. Track A6 also starts with an ADR on the
Motion-JPEG decoder and pixel conversion: common webcams give 1280x720 at
30 fps only as Motion-JPEG.

## Decision Drivers

- No abort, a timeout that becomes the neutral frame, release within a
  second (ADR-0008); no allocation per frame where that can be had.
- Licences on the allow list; crates.io only; no C toolchain in the build.

## Considered Options

Capture: (1) own backends on both systems; (2) own on Windows, nokhwa on
Linux; (3) a fixed fork of nokhwa.
Decoder: (A) the system where it decodes, `zune-jpeg` elsewhere;
(B) `zune-jpeg` everywhere; (C) libjpeg-turbo through `turbojpeg`.

## Decision Outcome

Chosen: 1 and A. The trait and the requirements a backend must meet are
those of ADR-0013; macOS is built first and fixes the trait.

- **Windows.** A module of `garim-capture` on Microsoft's `windows` crate
  (MIT OR Apache-2.0): a Media Foundation source reader asked for NV12
  with its converters left on, so the system decodes Motion-JPEG. nokhwa
  switches the converters off. Chromium lets Media Foundation decode on
  Windows. Whether hardware transforms are enabled is decided in A6 from
  a measurement.
- **Linux.** A module on the `v4l` crate (MIT, already in the lock file
  under nokhwa): memory-mapped streaming, each frame cut to the length
  the driver reports, a wait with a timeout. Chromium, OBS and libwebrtc
  all cut to that length. Motion-JPEG is decoded by `zune-jpeg`
  (MIT OR Apache-2.0 OR Zlib, pure Rust, pinned), to YCbCr.
  - Webcams may omit the Huffman tables. Published `zune-jpeg` supplies
    them only when a frame carries an `AVI1` marker; the fix is merged
    but unreleased. Until a release has it, the backend inserts the
    standard tables into such a frame in a reused buffer, as
    libjpeg-turbo does inside its decoder.
  - `zune-jpeg` allocates on every frame (17 allocations, 142 kB at
    1280x720, measured). That is recorded as the hot path's one
    exception, on Linux only, replacing the one ADR-0008 recorded for
    nokhwa; every other candidate allocates too.
- **Pixel conversion** on every system: the `yuv` crate
  (BSD-3-Clause OR Apache-2.0, pure Rust, writes into the caller's
  buffer, range and matrix given on every call).
- **nokhwa leaves the workspace** with the change that lands the macOS
  backend, together with the spike's example; S3's runners stay and
  measure the new backends. Until a system's backend lands, opening a
  camera there returns an error, which is the neutral frame.
- **Rules.** Accepting this ADR amends ADR-0008 (nokhwa is no longer the
  backend anywhere; its trait and criteria stay), and the hot-path
  sentence in `CLAUDE.md` and `rust.md` (the exception is the Linux
  decoder's allocation, not nokhwa's).
- **Dependencies approved by accepting:** `windows` (features limited to
  the Media Foundation and COM items used), `v4l`, `zune-jpeg`, `yuv`.

### Consequences

- Good, because one set of rules holds on three systems, Windows needs no
  decoder, and nothing with an unlisted licence or a C build enters.
- Bad, because Garim owns three capture backends with two cameras and two
  guests to test on, and the Linux path allocates per frame.
- License consequence: four crates, all on the allow list. `turbojpeg`
  would have brought IJG terms that its declared licence does not show.

### Confirmation

A6's tests through the trait ("camera returns nothing", "camera errors or
times out" end in the neutral frame); a frame without Huffman tables and
a frame with padding after its end decode in a test from synthetic JPEG
data; S3's three runners on the new backends against every criterion of
ADR-0008, the drop on Windows included; the allocation harness shows the
Linux exception and nothing else; `cargo deny check`.

## Pros and Cons of the Options

- **(2)** Good: least work now. Bad: two code paths, and Linux keeps the
  lost length, the missing timeout and the device held after stop.
- **(3)** Bad: no git dependencies (ADR-0013 rejected it for the same
  reason), and the faults are in each backend's design.
- **(B)** Good: one path. Bad: decoding on Windows that the system does
  already, and the allocation exception on every system.
- **(C)** libjpeg-turbo is what Chromium on Linux and libwebrtc use; it
  decodes frames without tables and is about twice as fast (2.0 ms
  against 4.0 ms at 1280x720 on an Apple M1). Bad: IJG is not on the
  allow list, the build needs CMake and, on x86, NASM, and its C code
  allocates per image as well.

## More Information

- S3: `docs/roadmap.md` section 9. Decoders, conversion and what other
  projects do, with lines:
  `research_notes/가림 캠 필터 공개코드 조사/mjpeg_decoders_and_conversion.md`.
- Not verified: the cost of Media Foundation's decoding and whether a
  hardware decoder exists on a given machine; whether common webcams
  send the `AVI1` marker; decode time on a 2018-class x86 laptop (the
  budget is 33 ms per frame). Amends ADR-0008; relates to ADR-0013.
