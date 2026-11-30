---
status: "proposed"
date: 2026-11-30
decision-makers: [project owner]
consulted: [spike S1 parts 1 and 2 (#22, #23), roadmap section 9, swift-cmio.md, ADR-0004, ADR-0010]
informed: [contributors]
---

# macOS transport: the host feeds the camera extension through its Core Media I/O sink stream

## Context and Problem Statement

On macOS the virtual camera is a Core Media I/O camera extension (ADR-0002),
a sandboxed system extension in another process. The host must hand it
covered frames, learn when an application starts reading the camera, and
never leave an application on a stale picture. The roadmap first assumed
one shared ring format for all three systems; spike S1 measured the route
macOS projects actually use, and task 0.8 asks for the decision.

## Decision Drivers

- Invariant 1 and `swift-cmio.md`: host absence shows the extension's
  placeholder, never a frame older than a timeout; wake from sleep and any
  error are neutral.
- ADR-0010: the virtual camera's transport carries the `OutputFrame` and
  control signals, and nothing else.
- The host opens the physical camera only while someone reads the virtual
  one, so the "someone reads" signal must be fast.
- No second process may put a picture on the user's camera.

## Considered Options

1. The extension's own **sink stream**, fed with the Core Media I/O C API.
2. IOSurfaces passed over a custom XPC or Mach service of the extension.
3. A shared-memory ring, the same format as on Windows and Linux.

## Decision Outcome

Chosen option: 1, because it is what the measured spike and every macOS
project read for it use, it needs no IPC of Garim's own, and it measured
well: 33 ms from enqueue to the extension's send, 71 ms to a browser frame.

- **Frames.** The host enqueues `CMSampleBuffer`s holding IOSurface-backed
  BGRA pixel buffers in the stream's one format, stamped with the host
  clock. The extension checks size, pixel format and surface before reading
  anything and drops what does not match.
- **Freshness.** The source stream is driven by a timer at the stream's
  frame rate. A fed frame is shown only while it is younger than ten frame
  intervals, counted from when the host queued it, on a clock that keeps
  counting during sleep; after sleep every queued frame is dropped.
  Otherwise the extension sends its placeholder. The host's timestamp can
  shorten a frame's life, never extend it. The value is confirmed in phase
  2 against ADR-0004's grace period.
- **Wake/sleep signal.** The extension pushes the number of reading clients
  as a custom device property (a string), taken from the stream's list of
  streaming clients, so a killed reader is counted out. The host listens
  with a property listener and keeps a slow poll as a backstop.
- **Who may feed.** Only the host. The framework's signing identifier was
  empty for every feeder in the spike, so the extension validates the
  client's code signature by process identifier against a requirement
  naming Garim's identifier and team. A client that fails is refused. A
  check that cannot run is also refused, and the camera shows the
  placeholder: lane B1 measures on a stock Mac whether the sandboxed
  extension can run this check; if it cannot, this ADR is revised before
  B1 ships anything. No client may take the session from the host.
- **Colour attachments.** A camera frame's buffer carries colour
  attachments that a plain stream format does not match. B1's design
  decides, with a measurement in two browsers and one meeting application,
  between stripping them in the host and declaring them in the format.
- **Host bindings.** `garim-vcam` uses `objc2-core-media-io`,
  `objc2-core-media`, `objc2-core-video` and `objc2-core-foundation`
  (0.3.x), behind the `VirtualCamera` and `CameraUsageMonitor` traits.
- The spike's counters property and its acceptance of any feeder do not
  ship; `platform/macos/ContainerApp`'s feeding modes are replaced by the
  host.

### Consequences

- Good, because no socket, XPC service or shared file of Garim's exists on
  macOS; the transport is the camera framework's own.
- Good, because host absence is decided inside the extension and was
  measured: a killed feeder gave the placeholder after 349 ms.
- Bad, because the timer adds up to one frame interval of delay against
  passing frames on arrival.
- Bad, because macOS shares no transport code with Windows and Linux; the
  shared part is the `VirtualCamera` trait, not a ring format.
- Bad, because the feeder check depends on something not yet measured.
- License consequence: the four binding crates are `Zlib OR Apache-2.0 OR
  MIT`. Two projects read for behaviour have no licence; only numbers and
  behaviour were taken, and the spike's code was written clean-room.

### Confirmation

Unit tests of the pure rules (freshness, age, sleep, session ownership) in
`platform/macos`; B1 adds tests that a foreign client is refused and that
an unsigned copy of the host cannot feed; the phase 2 tests that end in the
neutral frame include "host killed", "host stalled" and "wake from sleep",
observed through the extension.

## Pros and Cons of the Options

- **Sink stream.** OBS and ldenoue feed their extensions this way and so
  do the two unlicensed projects read for behaviour. Bad: the queue held 10
  samples although the stream declares 1, so age must be checked.
- **IOSurface over XPC.** Would allow a private protocol. Bad: a second
  IPC of Garim's own under ADR-0010; no camera extension using it was found
  (searches recorded in spike S1 part 2's plan); Apple's session on camera
  extensions names properties, not XPC, for talking to an extension.
- **Shared ring.** One format for three systems. Bad: a sandboxed system
  extension would need an app-group container file or shared memory it
  must be entitled to; nothing read does this on macOS; it adds a format
  to fuzz where the framework already moves buffers.

## More Information

- Measurements and precedents with source lines: `docs/roadmap.md` section
  9, "Spike S1, part 2", and pull requests #22 and #23. Staleness after
  OBS's Windows camera (ten missed intervals), Unity Capture (1 s) and
  v4l2loopback (configurable); the pushed count after lensbar and FastBG,
  where ldenoue polls every 2 s.
- Not verified: the feeder check from inside the sandbox; a killed reader;
  replacing the extension while the host feeds; sleep and wake on the
  device; a stock Mac (the spike's Mac has a custom System Integrity
  Protection configuration).
- Relates to ADR-0002, ADR-0004, ADR-0007 (platform bindings), ADR-0009,
  ADR-0010.
