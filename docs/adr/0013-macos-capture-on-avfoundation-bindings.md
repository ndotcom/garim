---
status: "proposed"
date: 2026-11-30
decision-makers: [project owner]
consulted: [spike S3 (#25), roadmap section 9, ADR-0007, ADR-0008, ADR-0011]
informed: [contributors]
---

# macOS capture is Garim's own code on the AVFoundation bindings, not nokhwa

## Context and Problem Statement

ADR-0008 chose `nokhwa` behind a `garim-capture` trait on condition that
spike S3 showed it working, and said that a system where nokhwa is the
cause of a failure "moves to option 3 by a new ADR". S3 found that on
macOS nokhwa 0.10.11 panics when a common USB webcam is asked for 1280x720
at 30 fps or for its highest frame rate, and opens it only at 160x90. This
ADR is that new ADR, for macOS only.

## Decision Drivers

- The camera a user plugs in must open at a useful size without a crash.
- The hot path allocates nothing per frame; a timeout is an error that
  becomes the neutral frame (ADR-0008, invariant 1).
- `rust.md`: crates.io only, no git dependencies; `unsafe` only in FFI.
- ADR-0011: the macOS driver takes IOSurface-backed pixel buffers.

## Considered Options

1. Capture code of our own on `objc2-av-foundation`.
2. A fixed fork of `nokhwa`.
3. Another crate: `ccap-rs`, `cameras` or `shiguredo_video_device`.
4. Keep nokhwa and work around it.

## Decision Outcome

Chosen option: 1, for macOS. `garim-capture`'s macOS backend calls
AVFoundation through `objc2-av-foundation` 0.3 (with `objc2`,
`objc2-foundation`, `objc2-core-media`, `objc2-core-video`), behind the
same trait ADR-0008 describes. Windows and Linux stay on ADR-0008 until
S3's guest measurements say otherwise.

What the backend must do, each point being something S3 or the source
showed nokhwa not doing:

- Choose size, pixel format and frame rate from one device format, never a
  format from one entry and a rate range from another; catch the
  Objective-C exception around configuration and return it as an error.
- List formats without configuring or locking the device.
- Ask for a native pixel format the device offers and report its
  four-character code as it is; conversion is `garim-capture`'s own code,
  after the trait.
- Hand out the newest frame as a retained `CVPixelBuffer` without a copy;
  keep one slot, newest wins; a frame that does not arrive within the
  trait's timeout is an error.
- Stop and release so that a second process sees the device free within a
  second; nothing unwraps on drop.
- Ask for camera permission without blocking forever.

The design, its tests on synthetic input and its measurement on the two
cameras with S3's runner belong to track A6; the example `spike_s3.rs` is
replaced there. The `unsafe` this needs is FFI glue (`rust.md`), each
block with a `// SAFETY:` comment.

### Consequences

- Good, because format selection, copies, queueing and timeouts are ours
  and follow Garim's rules instead of being worked around.
- Good, because the frame can stay an IOSurface from the camera to the
  extension's sink (ADR-0011).
- Bad, because Garim owns device quirks on macOS, with two cameras to test
  on today, and a second capture implementation exists beside nokhwa.
- Bad, because the macOS backend contains `unsafe` FFI that nokhwa hid.
- License consequence: the binding crates are `Zlib OR Apache-2.0 OR MIT`
  and `objc2` is MIT, all on the allow list. `cameras` (MIT OR Apache-2.0)
  is read as a reference for the calls; copied code would keep its header
  and be listed in `THIRD_PARTY.md`.

### Confirmation

A6's tests through the trait ("camera returns nothing" and "camera errors
or times out" end in the neutral frame); S3's runner repeated on the
built-in camera and the USB webcam with every criterion of ADR-0008,
including 1280x720 at 30 fps on the webcam, unplugging and sleep and wake;
`cargo deny check`.

## Pros and Cons of the Options

- **A fork of nokhwa.** Bad: `rust.md` forbids git dependencies, and the
  defects are in the backend's design (a copy and an allocation per frame,
  an unbounded queue, a receive that blocks forever, configuration on
  creation, a wrong format label), so a fork rewrites the backend while
  carrying three crates. Its unreleased 0.11 line has the same format bug.
- **Another crate.** `ccap-rs` pairs format and rate, is zero-copy and has
  a timeout, but brings a C++ build and has no dependents; `cameras` pairs
  correctly but copies every frame, forces BGRA and keeps stale frames;
  `shiguredo_video_device` is zero-copy but chooses by size only and can
  block on the permission request. Each misses a need; none was measured.
- **Keep nokhwa.** Bad: it cannot open the webcam at 1280x720 at all.

## More Information

- S3's measurements: `docs/roadmap.md` section 9 and pull request #25. The
  crates, with versions, licences and source lines:
  `research_notes/가림 캠 필터 공개코드 조사/camera_capture_crates.md`.
- Not verified: the Windows and Linux backends of nokhwa (S3's guests);
  that the USB webcam delivers 30 fps at 1280x720 through AVFoundation
  (the system's tool read 10 fps for one of its two formats at that size).
- Amends ADR-0008 for macOS; relates to ADR-0007 and ADR-0011.
