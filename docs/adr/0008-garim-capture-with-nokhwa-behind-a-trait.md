---
status: "accepted"
date: 2026-11-29
decision-makers: [project owner]
consulted: [research report §4, roadmap 0.3 and 0.7, rust.md, privacy-invariants.md]
informed: [contributors]
---

# A `garim-capture` crate using nokhwa behind a trait, proven by a capture spike

> Amended 2026-11-30 by ADR-0013 and ADR-0016: after spike S3 nokhwa is
> the backend on no system. The `garim-capture` crate, its trait and the
> criteria below stay; the hot path's allocation exception is now the one
> ADR-0016 records.
> The trait has since gained members for camera access and for reopening
> a camera; ADR-0013's amendment of 2026-12-02 names them.

## Context and Problem Statement

No crate in the layout owns camera capture and pixel-format conversion.
The report chose `nokhwa` over per-system capture code. Checking it again
found open defects that matter here: on macOS, opening a webcam that
offers several formats at one resolution aborts the process (issue 247,
"includes most Logitech UVC webcams"), and the camera is reported not
released after `stop_stream()` (issue 224), which bears on the one-second
release limit of phase 3. The larger projects that use nokhwa build it
from their own git forks, which `rust.md` and `deny.toml` forbid here.

## Decision Drivers

- One capture code path on three systems, if it can be had.
- No git dependencies; every licence on the allow list.
- A capture failure ends in the neutral frame, or in a dead process whose
  driver shows the "Garim is not running" frame. Never a raw frame, and
  never a frame on disk (invariant 4 names crash dumps).
- The camera is released within one second of the last consumer leaving.
  [2026-12-29, ADR-0032: this becomes "Garim's processes have released
  the camera within five seconds of the stop's start, or the surfaces say
  that it is unreleased": Garim does not see the device or its light, and
  measured ordinary closes took 0.4 to 1.7 s. It holds from the change
  that builds ADR-0032; until then the sentence above is not met when a
  driver does not answer.]
  (The Windows backend states two exceptions for the device, not the
  picture: ADR-0016, amendment of 2026-12-02 on the drop and close.)

## Considered Options

1. `nokhwa` from crates.io behind a `garim-capture` trait, with a spike.
2. A git fork of `nokhwa`.
3. Capture code per system in Rust (AVFoundation, Media Foundation, V4L2).
4. Another crate: `cameras` or `ccap-rs`.
5. GStreamer.

## Decision Outcome

Chosen option: 1, because it is the only single-code-path option the rules
allow, and the trait keeps the cost of being wrong to one crate.

- `garim-capture` owns the capture trait, the nokhwa implementation, a
  fake for tests, and pixel-format conversion, with no `cfg(target_os)`
  (amended 2026-11-30 by ADR-0013: on macOS the backend is Garim's own
  code on the AVFoundation bindings, in a module compiled only there,
  after spike S3 found nokhwa unable to open a USB webcam at 1280x720 and
  30 fps).
  Dependency: `nokhwa = "=0.10.11"`, `default-features = false`,
  `features = ["input-native"]`. The default feature `decoding` pulls
  `mozjpeg`, whose licence (IJG) is not on the allow list; the MJPEG
  decoder is chosen by an ADR at the start of A6.
- Roadmap 0.7 gains spike S3. It reads frames from the built-in camera and
  one USB UVC webcam on the Mac, and from a camera in each guest, and
  records only size, format, frame count and timings. It never shows,
  stores or logs a pixel; the maintainer agrees in that session and is the
  only person in view. It runs with core dumps and error reports switched
  off for its process, and checks at the end that none was written.
  It records, beside nokhwa's size and rate, what the system's own tool
  measured on the same device in task 0.1; any shortfall is a failure. So
  is an abort, also when no format is requested at open, and so is a call
  that does not return, or a device still in use one second later, after a
  stop, after the USB webcam is unplugged mid-stream, and after a sleep
  and wake. "In use" is read from a second process: on macOS
  `kCMIODevicePropertyDeviceIsRunningSomewhere`; on Linux a scan of
  `/proc/*/fd` for the device path, as i3status-rs does, leaving out
  `pipewire` and `wireplumber`, which always hold it; on Windows the
  sensor activity report (`IMFSensorActivitiesReport`), which lists the
  process still streaming from the camera. A probe that times out is
  recorded as unknown, not as released.
  A failure is investigated and recorded in the roadmap; if nokhwa is the
  cause and no setting avoids it, that system moves to option 3 by a new
  ADR. Callers see only the trait.
  Deviation approved by the maintainer on 2026-11-30 for the Mac part of
  S3, because no frame is looked at, shown or stored: the Mac's sharing of
  crash reports with Apple stays on ("켜도 상관은 없음"), so error reports
  are not switched off, and others may be in the cameras' view ("응
  상관없음"). The runner records the setting and lists any new report; a
  report is deleted only on the maintainer's word.
  For the Linux guest part the maintainer left the same point to the
  spike on 2026-11-30 ("굳이 물어보지 말고 알아서 해 시스템에 해가 가는것도
  아니잖아"): apport stays on in the guest, which only root can switch off,
  and the runner requires instead that the binary it runs is in the user's
  apport ignore list, that automatic reporting and the upload service are
  off, and that the core limit is 0 (`scripts/run_spike_s3_linux.sh`).
  For the Windows guest part, under the same words, error reports are
  switched off as this ADR asks, and more: Windows Error Reporting is
  disabled for the whole guest, its service is disabled (the setting alone
  still let it write and delete files at every abort), and kernel dumps
  are off (`scripts/run_spike_s3_windows.ps1`). Not covered on any
  system: memory paged to disk.
- nokhwa's macOS backend queues frames in an unbounded channel, allocates
  and copies each frame, and blocks forever when frames stop. The trait
  therefore hands out the newest frame and reports a timeout as an error;
  A6's design says what becomes of a blocked backend thread and its device.
  The allocation is an accepted exception to the hot-path rule: it stays
  on the capture thread, inside the backend, outside the region the
  allocation-counting harness counts, with its cost in `BUDGETS.md`. From
  the trait onward `garim-capture` allocates nothing per frame.
- A process that aborts must not leave frames in a core dump or an error
  report. The phase 2 design says how dumps are switched off at start-up
  on each system, with precedent, and tests that it is done.
- Accepting this ADR amends: `CLAUDE.md` (the crate joins the layout and
  the hot-path list, with the exception above); `rust.md` (the same);
  `orchestration.md` and `.claude/agents/privacy-reviewer.md` (capture
  joins the crates `privacy-reviewer` reviews); `engineering.md` (the crate
  sits beside `garim-vision`, depending only on `garim-core`);
  `privacy-invariants.md` (a dead process with dumps off is an allowed
  outcome); the roadmap: 0.1 (size and rate of the Mac's built-in and USB
  cameras, measured with the system's tool), 0.7 (three spikes; "never camera video" becomes
  "never camera video outside S3"), the phase 0 exit ("all spikes"), A6
  (its ADR), phase 2 (dumps off) and §6 (this list).

**The diagnostic record beside the trait.** `camera_diagnostics` returns
`Diagnostics`: what an open camera has seen, for a person checking a
backend. It is not part of the capture trait. Product code does not
read it; the `spike_s3` example prints it and tests read it. It holds
the format and rate in use, the format asked for, the pixel format and
colour matrix the last buffer carried, and counts: never a pixel, a
buffer, or any value computed from picture content. Its counts are
`pool_drops`, `late_drops`, `unknown_code`, `out_of_bounds` (a buffer of
a known format whose length, planes or lock did not hold the picture),
`flagged` (buffers the system marked as damaged) and `undecoded` (compressed
frames the decoder refused). `flagged` and `undecoded` are filled only
by a backend that reads the system's damage mark or runs Garim's own
decoder: Linux today. Elsewhere they read 0, which says nothing. On
Windows `out_of_bounds` is one combined count of every sample it could
not read. Each backend's `camera_diagnostics` doc says whether it fills
`flagged` and `undecoded`.

The source's verdict and the decoder's are kept apart, as FFmpeg's data
model keeps `AV_PKT_FLAG_CORRUPT` apart from `AV_FRAME_FLAG_CORRUPT` and
`decode_error_flags` (`libavcodec/packet.h` L658, `libavutil/frame.h`
L687-690, L769, at f45a79f6). The kernel marks the source's side alone
(`V4L2_BUF_FLAG_ERROR`,
`Documentation/userspace-api/media/v4l/buffer.rst` L499-505 at
19cc08c1). FFmpeg's own V4L2 input disagrees: it turns a flagged buffer
into an empty one (`libavdevice/v4l2.c` L584-589 at f45a79f6). Garim
does not, because one merged count could not say which side refused the
frames on the C922 in the Linux guest on 2026-12-02: 33 to 98 of about
350 frames per run were refused by the decoder; in a separate run of the system's reader (`v4l2-ctl
--stream-mmap --verbose`), none of 150 Motion-JPEG buffers carried the
error flag; and it took a second tool to find that out (issue #127).

A field is added to, removed from or given another meaning in
`Diagnostics` only with a line here, and none may hold picture content.
Relates to ADR-0013 and ADR-0016.
(Added 2026-12-02, approved by the maintainer.)

### Consequences

- Good, because tracks A2 and A6 start on synthetic frames whatever S3
  shows.
- Bad, because the abort in issue 247 cannot be caught. The output is then
  the driver's "Garim is not running" frame, but the user loses the camera
  until that system moves to option 3.
- Bad, because S3 needs a USB webcam on the maintainer's desk.
- License consequence: `nokhwa` is Apache-2.0 (crates.io; the report says
  Apache/MIT). No `deny.toml` change.

### Confirmation

S3's results go into the roadmap; tests
`capture_error_becomes_stage_error` and
`capture_that_stops_delivering_frames_times_out_to_neutral` against the
fake; `cargo deny check`; the release limit measured per system in phase 3.

## Pros and Cons of the Options

- **nokhwa from crates.io**: one API for three systems; `cargo check` of
  0.10.11 with `input-native` passes on this Mac. Bad: the defects above,
  57 open issues, last commit April 2026.
- **A git fork**: Cap, screenpipe and RustDesk do this to carry fixes.
  Bad: the rules forbid it, and a fork is a second project.
- **Per system**: OBS (mac-avcapture, win-dshow, linux-v4l2) and Cap
  (camera-avfoundation, camera-mediafoundation, camera-directshow) end up
  here, and each defect is ours to fix. Bad: three implementations before
  the first frame, with `cfg(target_os)` outside `garim-vcam`.
- **`cameras`, `ccap-rs`**: named by the report. Bad: no project other
  than their authors' was found using either.
- **GStreamer**: GNOME Snapshot uses it. Bad: the runtime would have to be
  bundled on macOS and Windows.

## More Information

- Issues: <https://github.com/l1npengfih/nokhwa/issues/247>,
  <https://github.com/l1npengfih/nokhwa/issues/224> (both open on
  2026-11-29). The repository was renamed; `l1npengtul/nokhwa`, the name
  the report uses, redirects to it.
- nokhwa 0.10.11 source: `Cargo.toml` (`default = ["decoding"]`),
  `src/backends/capture/avfoundation.rs` (unbounded channel, blocking
  `recv`).
- Cap's workspace: <https://github.com/CapSoftware/Cap/blob/main/Cargo.toml>.
- In-use probes: `research_notes`, camera_in_use_auto_activation.md
  (the CoreMediaIO property, which OverSight reads and whose code notes it
  is unreliable on M1 Macs, so S3 also reads
  `AVCaptureDevice.isInUseByAnotherApplication`; i3status-rs's `v4l.rs`;
  the Windows sensor activity monitor, which the note ranks as the most
  reliable of the three). Roadmap phase 3 measures release by the camera
  indicator going off or the capture device closing.
- Not verified: any nokhwa backend on Windows or Linux; whether issue 247
  reproduces here. S3 answers both.
- Relates to ADR-0002, ADR-0004, ADR-0007.
