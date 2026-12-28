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

**Amendment (2026-12-07; accepted by the coordinator under the maintainer's
delegation of 2026-12-02, to be reviewed by them): a camera mode of another
size is scaled to the output's, by the system where the system does it
right.** This settles the question the note above left open (issue #433).

- *Decided.* A camera is not refused for the size of its modes. A mode
  that needs no scaling is preferred as before, and a camera that works
  today keeps the mode it has. Otherwise a mode is scaled to 1280x720
  with the proportions kept and the picture cropped to fill, centred
  (option (e), unchanged).
- *Which mode, among those that need scaling.* The frame rate comes
  first. A mode's rate is counted as its best rate, but only up to the
  asked rate, and a mode reaches the asked rate when its best rate is at
  least that rate (its NTSC counterpart counts: 29.97 for 30). The mode
  with the higher counted rate is taken; among equals, one that covers
  the output before one that must be enlarged; among covering modes the
  one that keeps more of the picture after the crop. A smaller mode is
  enlarged when no mode that covers the output reaches the asked rate.
  The mode then runs at the asked rate when it offers it (or at its
  NTSC counterpart), else at its lowest rate above it, else at its
  highest. So a camera that offers
  1920x1080 only at 5 frames a second and 640x480 at 30 runs at
  640x480, enlarged; one that offers 1920x1080 only at 60 runs it at
  60. Why rate first: a picture at five frames a second fails its user
  in front of others more surely than a soft one; neither uncovers a
  face. This differs in one point from the choice among modes that need
  no scaling, which stays as it is: there a mode must offer the asked
  rate itself (as Chromium on macOS asks among exact sizes,
  `FindBestCaptureFormat` in `video_capture_device_avfoundation.mm`); here a
  faster mode counts as reaching it (as libwebrtc prefers a rate at or
  above the request, `device_info_impl.cc`, and Firefox adds no penalty
  above the ideal, `MediaTrackConstraints.h`); that precedent holds for
  faster modes only. Counting 29.97 as reaching 30 has no precedent as
  an equality: projects that test a match keep the two apart (FFmpeg's
  `avfoundation.m`, Chromium on macOS, OBS's `OBSAVCapture.m`,
  GStreamer's `avfvideosrc.m`), and projects that rank by distance take
  29.97 for 30 at a negligible cost (Chromium on Windows, OBS's
  `win-dshow.cpp`, Blink). With the rate as the first key any distance
  would put 640x480 at 30 before 1920x1080 at 29.97, so to reach the
  distance-ranking projects' outcome that pair, and only it (a factor
  of 1000/1001: 29.9 does not reach 30), counts as equal; the mode
  still runs at 29.97. No outside project ranks
  the rate before the size among modes that do not match: libwebrtc,
  Firefox and Chromium on Windows (`capability_list_win.cc`) rank the
  size first; rate first is Garim's own choice for the reason given.
  Blink's constraint code and Firefox would take 1440x1080 before
  1920x1080 for a plain 1280x720 request (an aspect term only when the
  page asks for one); Garim takes 1920x1080, because it always crops to
  16:9.
- *Who scales.* On macOS the system: the capture output is asked for the
  output's width and height with the scaling mode "resize, aspect fill".
  Measured on 2026-12-07 on macOS 26.6.2 with two cameras: from every
  mode tried (1920x1080, 16:9 and 4:3 modes down to 640x360) the buffers
  arrived at 1280x720, cropped to fill, in every pixel code the backend
  reads, at the camera's rate; without the scaling-mode key, or with
  "fit", the size is silently ignored whenever it would enlarge or change
  the proportions, while the settings read back still name it. So
  each delivered buffer is checked against the output's size, and a
  camera that ignores the request has every buffer refused: the output
  stays neutral and the window names the cause, as with every capture
  error (no such camera has been seen). Apple's headers state limits on
  enlarging and on changing the proportions for iOS only and are silent
  for macOS: the behaviour rests on Chromium shipping it and on the
  measurement. On Windows the Source Reader's video processor (the
  attribute `MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING`) resizes,
  but into the asked size it fits the picture with bars, which (f)
  rejects; so the reader is asked for the camera mode's own proportions
  at a size that covers the output, and the existing centred crop takes
  1280x720 from it. Measured on 2026-12-07 in the Windows guest on
  synthetic files, not on a camera: accepted from every size tried,
  enlarging included, with no bars; after the processor the buffer's own
  pitch is not its width, and the range of the samples is as asked only
  when the processor knows the input's range, so the range is asked for
  and read back, never assumed; a camera's own types are untested until
  one is attached to the guest. On Linux nothing changes while Linux is paused: a
  mode that cannot be cropped is still refused.
- *Considered.* (1) Keep refusing: no comparable project refuses a camera
  for its size (libwebrtc crops centred and scales,
  `api/video/i420_buffer.cc`; Chromium on macOS asks the system for
  aspect fill, `media/capture/video/apple/video_capture_device_avfoundation.mm`).
  They disagree on what to do instead: OBS, FFmpeg and GStreamer accept
  only a size the camera lists, and WebRTC takes the nearest listed mode
  and scales it itself.
  (2) Run the pipeline at the camera's size: the three virtual-camera
  drivers are fixed at 1280x720 (ADR-0011, ADR-0021, ADR-0022), so a
  scale would still be needed before the output. (3) Garim's own scaler
  on every system: more code and more work on the capture thread than
  the system's own route where that route is verified; kept for a system
  that has none or does it wrong. (4) Never enlarge, as the W3C capture
  specification and Blink do ("MUST NOT be upscaled"): a browser can hand
  a smaller picture on; Garim's drivers cannot, so not enlarging means
  refusing the camera. (5) Bars: rejected above as (f).
- *What it costs.* An enlarged face has more pixels and no more detail,
  and the mask-ready gate's size floors are counted in the frame's
  pixels: enlarging lets a small face pass them. (Corrected on
  2026-12-07, the day this was written: the sentence here said that
  under the Mask style the faces of such a camera are mostly blurred,
  on one 640x480 recording that never met the gate's start test when
  enlarged by 1.5. That recording's face is about 43 pixels between the
  eyes, far above the floors, so the floors do not explain it, and why
  it never started is not known. Measured since, on three stretches of
  one person's 854x480 webcam enlarged by 1.5: the faces are mostly
  masked, not blurred, and on the smallest of them, about 16 pixels
  between the eyes before enlarging, a deep turn of the head is read as
  a moderate one and the mask is drawn short of the nose on 25 looked
  frames; unenlarged, that face is refused in the same turn. So the
  gate does not yet refuse what an enlarged small face makes
  untrustworthy; this is to be settled before the Mask style's hold is
  switched on, which it is not.) The other styles cover as usual. The camera most likely to reach this path offers 1920x1080 as
  Motion-JPEG at 30 and uncompressed only at a low rate; rate first
  then takes the Motion-JPEG mode, decoded and scaled by the system,
  which no camera at hand could show. The system's scaling was measured on
  macOS 26.6.2 only, and Garim runs from macOS 14: on an earlier system
  that ignored the request every buffer would be refused, and no frame
  sent as it is. Motion-JPEG modes and a 4:3 mode taller than
  720 lines were not available to measure. The system's cost on macOS
  was not separable from the probe's own in the measurement; the backend
  is measured with the request set before it merges, and the number goes
  into `BUDGETS.md`.
- *Unchanged.* A picture that arrives in a size the capture cannot use is
  an error of the capture (`FormatNotOffered`), never a frame sent as it
  is. No dependency is added.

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

## Amendment, 2026-12-28: Windows: scaling by the reader's video processor, on a camera (#433, #1012)

Entered by the coordinator from the Windows lane's draft and device rows; decided in that lane's plan and design (four and two red-team readings); wording to be reviewed by the maintainer.

The paragraph above said the scaling was measured on synthetic files and not on a camera. On a
camera (a Logitech C922 on Windows 11 build 26300, ARM64, 2026-12-27) it was refused at every
size: with the reader's video processor enabled, a scaled output type set after the native type
made the reader leave the chosen native type for another mode of the camera (Motion-JPEG
640x480) and deliver that picture with bars at the size asked; the read-back of the native type
refused the open, as it should. Three things are changed.

1. The camera's mode is set through `IMFSourceReaderEx::SetNativeMediaType`, which sets the
   type the source produces and adds no transform, and the scaled output type is set after it.
   Measured on that camera at three sizes (reducing, covering and enlarging), the native type
   stays the chosen one. Setting the native type as a current type first, as OpenCV's
   Media Foundation backend does, holds only while the output keeps the native size.

2. The processor's frame-rate conversion is switched off (`MF_XVP_DISABLE_FRC` on the chain's
   video-processor transform, before the first sample is requested). By default the processor
   converts the frame rate to the output type's: with the camera delivering 4.9 pictures a
   second it handed out 30. A frame's capture time on Windows is its arrival (this ADR), which
   is the time of a capture only while every sample the reader hands out is one picture the
   camera took. Conversion off is the condition of that; an open in which the processor cannot
   be found or refuses the attribute is refused.

3. Under scaling, a type change reported by the reader (the native or the current type) ends
   the session with the capture error "format not offered", and the sample that reports it is
   not handed on. The processor was asked for one conversion and checked once at the open; a
   changed type is a camera mode or a chain that was not checked. The loop sends the neutral
   frame; the session is not reopened by itself: the window's camera row offers the retry.
   Without scaling a type change is followed as before.

Limits, stated: one camera and one Windows build were measured. A Motion-JPEG native type under
scaling runs the same calls and was not measured (the camera offered NV12 at every size); a
session of that kind that reports a type change after its open is ended by rule 3. A chain the
reader rebuilds without reporting a type change would not be seen. No test on the build
machines can tell the native call from the earlier one or conversion on from off (a file has
one type); the device measurements are the evidence. On that camera, through Garim's own open
path at the merged change (2026-12-28): outputs of 1000x562, 1280x800, 1280x960 and 2560x1440
opened on the native modes 1024x576 and 1920x1080 (before: refused, 48 of 48); 300 frames in
9.94 to 9.97 seconds, as the native control; forty opens with no type change reported; under
long exposure 60 or 61 frames in 12 seconds at every scaled size against 59 or 60 for the
control; ten minutes of streaming at 1000x562 (18000 frames) and at 2560x1440 (18005 frames)
with nothing dropped and no session lost. A chain the reader rebuilds without reporting a type
change is not seen and would convert the frame rate again; the cost would be capture times off
by up to a camera frame interval and one capture counted as several, never an unchecked
picture. The first frame of a scaled session usually came within 0.35 seconds; at 2560x1440 it
twice took more than two seconds (2.8 seconds once), which the loop meets as capture timeouts
before the first frame. Not read: the delivered buffer's size and edges through Garim's own
path (the backend refuses a layout that is not the size asked; the absence of bars was
measured with a probe making the same calls), and the frame count under long exposure late in
a stream.

Precedent: Microsoft Learn, `IMFSourceReaderEx::SetNativeMediaType` and `MF_XVP_DISABLE_FRC`;
OrbbecSDK_v2 (`src/platform/usb/uvc/WmfUvcDevicePort.cpp`) and streamlib
(`media_foundation_camera_capture/mod.rs`) set the native type that way before the current
type; Chromium sets the attribute on its own video processor
(`media/gpu/windows/mf_video_processor_accelerator.cc`); OpenCV logs a type change and carries
on (`modules/videoio/src/cap_msmf.cpp`), as every Source Reader user read does, and none of
them scales through the reader. No project was found that lets the Source Reader scale a
camera.
