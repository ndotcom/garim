---
status: "accepted"
date: 2026-11-30
decision-makers: [project owner]
consulted: [spike S1 (#22, #23), roadmap section 9, swift-cmio.md, ADR-0002, ADR-0010]
informed: [contributors]
---

# macOS transport: the host feeds the camera extension through its Core Media I/O sink stream

## Context and Problem Statement

On macOS the virtual camera is a sandboxed Core Media I/O camera extension
in another process (ADR-0002). The host must hand it covered frames, learn
when an application reads the camera, and never leave a reader on a stale
picture (a host that is alive and late may send a frame it already sent
again, with a new stamp, within the bound of ADR-0004's amendment of
2026-12-03). ADR-0002 assumed one frame ring for all systems; spike S1 measured
the route macOS projects use. This ADR amends ADR-0002 for macOS: no ring
and no generated C header here.

## Decision Drivers

- Invariant 1 and `swift-cmio.md`: host absence shows the placeholder,
  never a frame older than a timeout; sleep, wake and errors are neutral.
- ADR-0010: the transport carries the `OutputFrame` and control signals.
- The host opens the physical camera only while someone reads the virtual
  one; another process should not put a picture on the user's camera.

## Considered Options

1. The extension's **sink stream**, fed with the Core Media I/O C API.
2. IOSurfaces over a custom XPC or Mach service of the extension.
3. A shared-memory ring, as on Windows and Linux.

## Decision Outcome

Chosen option: 1. Every macOS project read for this uses it, it adds no
IPC of Garim's own, and it measured 33 ms from enqueue to the extension's
send and 71 ms to a browser frame.

- **Frames.** One format in phases 1 to 3: 1280x720 BGRA at 30 fps,
  IOSurface backed, stamped with the host clock. The extension checks size,
  format and surface before reading and drops what does not match.
- **Freshness.** The source stream is timer driven. A fed frame is shown
  only while younger than 333 ms, counted from when the host queued it, on
  a clock that counts sleep; after sleep, queued frames are dropped until
  the queue is empty. Otherwise the extension sends its placeholder. The
  host's timestamp can shorten a frame's life, never extend it. (A host
  that is alive and late may send a frame it already sent again, with a
  new stamp, within its own bound: ADR-0004's amendment of 2026-12-03.
  The extension's rule is unchanged.)
- **Reader signal.** The extension pushes the number of reading clients as
  a custom device property (a string), from the stream's list of streaming
  clients, not from start and stop calls, which a killed reader never
  sends (B1 measures it). The host listens and also reads it every 5 s in
  case a notification is lost (lensbar's backstop). The count reveals no
  more than the system's "running somewhere" property.
- **Who may feed.** The feeder cannot be authenticated soundly: the
  framework gives the extension a process identifier, a signing identifier
  that was empty in the spike and in two other projects, and no audit
  token; its sandbox refuses the signature lookup by process identifier,
  and Apple advises against security decisions by process identifier. So
  the first client to feed owns the session, by the framework's client
  identifier, and no other client takes it while the owner is connected
  and streaming. A host whose frames are not consumed tells the user that
  another program, or a stuck earlier copy of Garim, is using Garim
  Camera. That notice is the only mitigation: a program already running as
  the user that feeds first can show any picture as Garim Camera's,
  including an uncovered one if it has camera permission.
- **Host.** `garim-vcam` finds the device by its fixed identifier through
  the C API, finds it again when the system's device list changes (an
  extension update replaces the device; B1 measures this), and uses
  `objc2-core-media-io` 0.3 with `default-features = false` and the
  modules it needs, plus `objc2-core-media`, `objc2-core-video`,
  `objc2-core-foundation`, and `block2` and `dispatch2` directly (the
  property listener takes a block and a queue), behind the `VirtualCamera`
  and `CameraUsageMonitor` traits.
- B1 decides by measurement whether the host strips a camera frame's
  colour attachments or the format declares them. The spike's counters
  property, feeding modes and "newest client takes over" rule do not ship.

### Consequences

- Good, because Garim opens no socket, XPC service or shared file, and
  host absence is decided in the extension (placeholder 349 ms after a kill).
- Bad, because the timer adds up to a frame interval of delay; macOS shares
  only the trait with the other systems.
- Bad, because a local program that feeds first is not prevented, only
  reported.
- License consequence: the binding crates and what they pull in (`objc2`,
  `objc2-foundation`, `block2`, `dispatch2`, `bitflags`, `libc`) are MIT,
  `MIT OR Apache-2.0` or `Zlib OR Apache-2.0 OR MIT`. From two unlicensed
  projects only numbers and behaviour were taken.

### Confirmation

Unit tests of the pure rules in `platform/macos`; B1 adds
`a_second_feeder_is_refused_while_the_owner_streams`,
`the_host_reports_when_it_is_not_the_owner` and
`the_device_is_found_again_after_the_list_changes`; phase 2 tests host
killed, host stalled and wake from sleep. Accepting this ADR edits
ADR-0002 and `swift-cmio.md` in the same change.

## Pros and Cons of the Options

- **Sink stream.** OBS, ldenoue, tethercam and isocast feed this way. Bad:
  the queue held 10 samples though the stream declares 1, so age is checked.
- **IOSurface over XPC.** Bad: Apple's DTS says the extension's Mach
  service is not usable for XPC and points to a custom property and a sink
  (forum thread 706184); no project using it was found.
- **Shared ring.** Bad: the sandboxed extension would need a shared
  container; no project read does this.
- Feeder check: OBS and tethercam accept any client; isocast pins by client
  identifier; anarlog uses a private call. Garim pins, no private call.

## More Information

- Measurements and precedents: `docs/roadmap.md` section 9, spike S1.
  Bindings: moq-dev/studio uses `objc2-core-media-io`; proteus,
  camera-center and picoo-camera write `extern "C"` by hand.
- Feeder: Apple forum threads 72881, 681053, 853041; Fitzl,
  CVE-2020-14977; isocast `Camera.swift`; anarlog `SinkGate.swift`.
- Not verified: a killed reader; an extension update while feeding; sleep
  and wake; a stock Mac. Amends ADR-0002; relates to ADR-0007, 0009, 0010.

## Amendment, 2026-12-08: 0.1.0 ships with the sink open to any local client

Approved by the maintainer on 2026-12-08: asked whether 0.1.0 may ship
with the camera extension's sink open to any local program, as OBS
does, with Garim's notice and a line in the release notes, closing it
being a task after the release, they answered "응".

- **Decided.** In 0.1.0 any local client may feed the sink, and the
  newest client takes over, as OBS (`OBSCameraStreamSink.swift`) and
  ldenoue/cameraextension do. The mitigation is Garim's notice when it
  is not the owner (`docs/ui-spec.md` section 4, the row "Another
  program feeds Garim Camera"), and a line in the release notes. The
  first-feeder rule and the test
  `a_second_feeder_is_refused_while_the_owner_streams` are not built.
- **What another program of the same user can and cannot do.** It can
  show its own picture under Garim Camera's name while it runs. It can
  read nothing through the sink. Garim says so in its window while
  Garim runs, and nobody says so when Garim does not run.
- **What still does not ship.** The spike's counters property and the
  tool's feeding modes, with the per-frame block-code decoding, are
  removed before the release. The feeder's process identifier is
  neither logged at notice level nor kept.
- **After the release.** Admitting only Garim's host is a task after
  the release, research first: the framework gives the extension no
  trustworthy identity of a client (the signing identifier was empty in
  the spike).
- **Sentences this replaces.** In "Who may feed": "So the first client
  to feed owns the session, by the framework's client identifier, and
  no other client takes it while the owner is connected and streaming."
  and "That notice is the only mitigation: a program already running as
  the user that feeds first can show any picture as Garim Camera's,
  including an uncovered one if it has camera permission." In the
  bullet on B1: "The spike's counters property, feeding modes and
  'newest client takes over' rule do not ship." (the first two still do
  not; the rule ships). In "Consequences": "Bad, because a local
  program that feeds first is not prevented, only reported." (in 0.1.0
  a program that feeds at any time takes the sink, and is reported
  while Garim runs). In "Confirmation", the test
  `a_second_feeder_is_refused_while_the_owner_streams`. In "Pros and
  Cons of the Options": "Garim pins, no private call." (in 0.1.0 Garim
  accepts any client, as OBS and tethercam do; still no private call).
  ADR-0012's paragraph "Another program's feed, on macOS" already
  assumes the newest client takes the sink and stands as written.
