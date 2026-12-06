---
status: "accepted"
date: 2026-11-30
decision-makers: [project owner]
consulted: [roadmap task 0.8 (the type freeze), ADR-0011, ADR-0013, ADR-0015, ADR-0016, engineering.md]
informed: [contributors]
---

# One working format (BGRA), one capture clock, and a picture cropped to fill the output

## Context and Problem Statement

The shared types of `garim-core` are frozen at the end of phase 0, and
nine tracks then build on them at once. Three decisions cross crate
borders and had no home: which pixel format a frame has after the capture
trait, which clock a frame's capture time is read from, and what happens
when the camera's size or shape differs from the virtual camera's.
ADR-0013 words the trait as handing out "planes, strides, size and the
pixel format"; the spikes and ADR-0016 since showed what the systems give.

## Decision Drivers

- A type the tracks share must not carry what only one of them needs.
- A frame's age must mean the same in every crate of the host.
- Nothing is decided by a default nobody chose.

## Considered Options

Format after capture: (a) BGRA only; (b) the camera's own layout (NV12,
YUY2) carried through with range and matrix.
Clock: (c) the system's sleep-counting clock; (d) `std::time::Instant`.
Camera shape against output shape: (e) crop to fill, centred; (f) bars;
(g) stretch.

## Decision Outcome

Chosen: (a), (c) and (e). The maintainer chose (e) for the framing when
accepting, on 2026-11-30.

- **Format.** After the capture trait a frame is 8-bit BGRA in one plane
  with a stride, full-range sRGB, no colour attachments, alpha `0xFF` on
  output. A capture backend reads its device's range and matrix and
  converts once (ADR-0013, ADR-0016); a transport whose driver wants YUY2
  or NV12 converts on the way out, in `garim-vcam`. Every such output
  conversion, on every system, is BT.601 limited range by one integer
  rule: `Y = ((66R + 129G + 25B + 128) >> 8) + 16`,
  `Cb = ((-38R - 74G + 112B + 128) >> 8) + 128`,
  `Cr = ((112R - 94G - 18B + 128) >> 8) + 128`, with the chroma of a
  block taken from the rounded average of its pixels' R, G and B
  (Microsoft's published coefficients, which round to nearest; libyuv's C
  row function has the same coefficients and truncates the chroma,
  `source/row_common.cc` L562-566 at 871eb273; Garim rounds, so the same
  picture leaves every system in the same colours). The Windows filter
  converts in the consumer's process, in C++, by the same rule (ADR-0021)
  (added 2026-12-02). This amends ADR-0013's
  sentence on the trait: the view has one plane and one format. The macOS
  sink takes BGRA, and OBS's camera extension sends BGRA with no
  attachments; OpenCV's wrapper feeds YuNet BGR. OBS, Chromium,
  libwebrtc, GStreamer and FFmpeg carry YUV through, and each then
  carries range and matrix on every frame.
- **Clock.** A frame's capture time is a duration on the system's
  sleep-counting clock from the system's own origin: `mach_continuous_time`
  on macOS, `CLOCK_BOOTTIME` on Linux, the performance counter on
  Windows. Any crate that needs "now" reads that clock itself, in its
  platform code; `garim-core` only subtracts. `std::time::Instant` stops
  during sleep on macOS and Linux (Rust 1.100.1's sources), which would
  let a frame from before a sleep look fresh. A frame is stamped when it
  arrives, not with the device's own timestamp. On macOS the sample
  buffer keeps host time, as ADR-0011 says; this capture time is never
  written into it. Waking still starts a new capture generation.
- **Framing.** The output size is fixed while a capture generation
  lasts. The capture backend delivers frames already at that size, scaled
  once. With (e) the proportions are kept and the picture is cropped to
  fill, centred: a 4:3 camera in a 16:9 output loses a quarter of its
  height. The W3C
  specification says a resized picture "MUST NOT be … stretched", and
  Chromium crops. A reader choosing another format (Windows) starts a new
  generation, which is the neutral frame. No driver changes its format
  under a reader (the Core Media I/O header; v4l2loopback). Detection
  runs on the delivered picture: what is cropped away is not sent.
- **Left to A6**: how the scaling is done on each system and what it
  costs, with a number in `BUDGETS.md`; whether a new dependency is
  needed for it is asked then.

**Note (2026-12-06; not an amendment): the scaling above is not built.** What exists crops and never scales: a camera mode is used only when one side equals the output's (1280x720) and the other is at least as long, and is cropped centred; a camera that offers no such mode (640x480 alone, or 1920x1080 alone) is refused with `FormatNotOffered`, and the window says its picture format cannot be used. The sentence about a 4:3 camera losing a quarter of its height holds for a 4:3 mode 1280 pixels wide and for no other. Whether to scale in the backend as written here, to run the pipeline at other sizes, or to keep refusing is open (issue #433); until it is decided, this paragraph's "scaled once" and "Left to A6" describe an intention, and the code is what the product does.

**Amendment (2026-12-02, accepted by the maintainer): `garim-capture`
exposes the capture clock and names the default device.** The sentence
"Any crate that needs 'now' reads that clock itself, in its platform
code" is replaced by: `garim-capture` reads the clock, in each backend,
and exposes that one reading as `capture_now()`; another crate that
needs "now" calls it. Reason: the readings need `unsafe`
(`mach_continuous_time`, `clock_gettime`, `QueryPerformanceCounter`),
which `rust.md` keeps out of `garim-app`, and a second definition could
drift from the one that stamps frames. Considered: a reading in
`garim-app`'s `platform` module (a new `unsafe` exception and a second
definition). `garim-core` still only subtracts. On a system without a
capture backend `capture_now` reads zero; no frame is stamped there.
Also new in the crate's public surface: `Capture::default_device`, the
first camera listed, never Garim Camera (on macOS the listing leaves it
out today; the Linux and Windows listings do so when their virtual
cameras land, issue #148; Chromium's constraint code lets
the first in the list win ties,
`media_stream_constraints_util_video_device.cc` L1039 at 77587a9c); the
system's default camera where the system names one is added by a later
task, after a measurement on a Mac.

### Consequences

- Good, because the shared frame type needs no colour field and every
  track tests against one layout; a frame's age survives sleep.
- Bad, because on Windows and Linux a YUV camera picture is converted to
  BGRA and back to YUV for the driver (3.7 MB a frame at 1280x720,
  unmeasured), and, with (e), a 4:3 camera's top and bottom are not sent.
- License consequence: none; no code or dependency is taken here.

### Confirmation

The freeze's tests in `garim-core` (one format; ages computed from two
capture times; a plan older than the limit refused at any frame rate);
A6's tests that a 4:3 synthetic frame comes out cropped, centred and
unstretched at the output size, and that a cover region computed on the
delivered frame still contains the face box; the conversion costs in
`BUDGETS.md`.

## Pros and Cons of the Options

- **(b)** Good: no conversion to BGRA and back on Windows and Linux. Bad:
  range and matrix on every frame, covers and detector input written per
  layout, and when a camera states neither, the sources disagree on the
  default (Media Foundation and OBS assume BT.709; DXVA2 and GStreamer
  switch at 576 lines; V4L2's documentation says BT.601 for webcams).
- **(d)** Good: nothing to write. Bad: stops during sleep on two systems;
  Rust's change to count it was closed unmerged (PR 88714).
- **(f) Bars.** akvirtualcamera offers it. Good: the whole picture is
  sent. Bad: black bars in every call with a 4:3 camera, and a face
  smaller in the frame.
- **(g) Stretch.** OBS on Windows and akvirtualcamera's default. Bad:
  faces are widened.

## More Information

Sources with commits and lines:
`research_notes/가림 캠 필터 공개코드 조사/shared_types_precedents.md`
(sections 1 to 3 and 6). Amends ADR-0013; relates to ADR-0011, ADR-0015
and ADR-0016. Not found: how Zoom or Snap Camera frame a mismatched
camera (only forum threads).
