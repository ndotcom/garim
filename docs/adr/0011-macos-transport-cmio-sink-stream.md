---
status: "proposed"
date: 2026-11-30
decision-makers: [project owner]
consulted: [spike S1 (#22, #23), roadmap section 9, swift-cmio.md, ADR-0002, ADR-0010]
informed: [contributors]
---

# macOS transport: the host feeds the camera extension through its Core Media I/O sink stream

## Context and Problem Statement

On macOS the virtual camera is a sandboxed Core Media I/O camera extension
in another process (ADR-0002). The host must hand it covered frames, learn
when an application starts reading the camera, and never leave a reader on
a stale picture. ADR-0002 assumed one frame ring for all systems; spike S1
measured the route macOS projects use, and task 0.8 asks for the decision.
This ADR amends ADR-0002 for macOS: no ring and no generated C header here.

## Decision Drivers

- Invariant 1 and `swift-cmio.md`: host absence shows the placeholder,
  never a frame older than a timeout; sleep, wake and errors are neutral.
- ADR-0010: the transport carries the `OutputFrame` and control signals.
- The host opens the physical camera only while someone reads the virtual
  one, so that signal must be fast.
- Another process should not be able to put a picture on the user's camera.

## Considered Options

1. The extension's **sink stream**, fed with the Core Media I/O C API.
2. IOSurfaces passed over a custom XPC or Mach service of the extension.
3. A shared-memory ring, the same format as on Windows and Linux.

## Decision Outcome

Chosen option: 1. It is what every macOS project read for this uses, it
adds no IPC of Garim's own, and it measured 33 ms from enqueue to the
extension's send and 71 ms to a browser frame.

- **Frames.** One format in phases 1 to 3: 1280x720 BGRA at 30 fps,
  IOSurface backed, stamped with the host clock. The extension checks size,
  format and surface before reading and drops what does not match.
- **Freshness.** The source stream is timer driven. A fed frame is shown
  only while younger than 333 ms, counted from when the host queued it, on
  a clock that counts sleep; after sleep, queued frames are dropped until
  the queue is empty. Otherwise the extension sends its placeholder. The
  host's timestamp can shorten a frame's life, never extend it.
- **Reader signal.** The extension pushes the number of reading clients as
  a custom device property (a string), from the stream's list of streaming
  clients rather than from start and stop calls, which a killed reader
  never sends (B1 measures the killed reader). The host listens and also
  reads it every 5 s in case a notification is lost (lensbar's backstop).
  The count tells a process nothing it cannot see from the system's
  "running somewhere" property. Accepting this ADR amends `swift-cmio.md`,
  which names start and stop as the signal.
- **Who may feed.** There is no sound way to authenticate the feeder: the
  framework gives the extension a process identifier and a signing
  identifier that was empty in the spike and in two other projects, no
  audit token, and its sandbox refuses the signature lookup by process
  identifier (two projects report EPERM); Apple advises against security
  decisions by process identifier, which an exec race defeats. So: the
  first client to feed owns the session, identified by the framework's
  client identifier, and no other client can take it while the owner is
  connected and streaming. The host detects that it is not the owner (its
  frames are not consumed) and tells the user that another program is
  using Garim Camera. What remains: a program already running as the user
  can feed the camera before Garim does. It cannot make Garim send an
  uncovered frame, since the extension opens no camera and the sink only
  receives. The spike's "newest client takes over" rule does not ship.
- **Host.** `garim-vcam` finds the device by its fixed identifier through
  the C API, finds it again when the system's device list changes (an
  extension update replaces the device; B1 measures this), and uses
  `objc2-core-media-io` 0.3 with `default-features = false` and the
  modules it needs, plus `objc2-core-media`, `objc2-core-video`,
  `objc2-core-foundation`, behind the `VirtualCamera` and
  `CameraUsageMonitor` traits.
- B1's design decides, with a measurement in two browsers and one meeting
  application, whether the host strips a camera frame's colour attachments
  or the stream format declares them. The spike's counters property and
  feeding modes do not ship.

### Consequences

- Good, because no socket, XPC service or shared file of Garim's exists on
  macOS, and host absence is decided inside the extension (measured: a
  killed feeder gave the placeholder after 349 ms).
- Bad, because the timer adds up to one frame interval of delay, and macOS
  shares only the trait, not transport code, with the other systems.
- Bad, because a local program can impersonate the feeder if it starts
  first; Garim can detect and report it, not prevent it.
- License consequence: the binding crates and what they pull in (`objc2`,
  `objc2-foundation`, `block2`, `dispatch2`, `bitflags`, `libc`) are MIT,
  `MIT OR Apache-2.0` or `Zlib OR Apache-2.0 OR MIT`. Two projects read for
  behaviour have no licence; only numbers and behaviour were taken.

### Confirmation

Unit tests of the pure rules in `platform/macos`; B1 adds
`a_second_feeder_is_refused_while_the_owner_streams`,
`the_host_reports_when_it_is_not_the_owner` and
`the_device_is_found_again_after_the_list_changes`; phase 2's neutral-frame
tests cover "host killed", "host stalled" and "wake from sleep".

## Pros and Cons of the Options

- **Sink stream.** OBS, ldenoue, tethercam and isocast feed this way. Bad:
  the queue held 10 samples though the stream declares 1, so age is checked.
- **IOSurface over XPC.** Bad: Apple's DTS says the extension's Mach
  service is not usable for XPC and points to a custom property and a sink
  instead (forum thread 706184); no project using it was found.
- **Shared ring.** Bad: the extension runs as a system user in a sandbox
  and would need a shared container it must be entitled to; nothing read
  does this, and it adds a format to fuzz.
- Feeder check alternatives: accept any client (OBS, tethercam); a
  signature check where the system allows it plus pinning by client
  identifier (isocast); a private system call for the signing identity
  (anarlog). Garim takes the pinning without a check that cannot run, and
  no private call.

## More Information

- Measurements, constants and their precedents: `docs/roadmap.md` section
  9, spike S1 parts 1 and 2. Bindings precedent: moq-dev/studio uses
  `objc2-core-media-io`; proteus, camera-center and picoo-camera write
  `extern "C"` by hand.
- Feeder authentication: Apple forum threads 72881, 681053, 853041; Fitzl,
  CVE-2020-14977; isocast `Camera.swift`; anarlog `SinkGate.swift`.
- Not verified: a killed reader; an extension update while the host feeds;
  sleep and wake on the device; a stock Mac.
- Amends ADR-0002 (macOS); relates to ADR-0007, ADR-0009, ADR-0010.
