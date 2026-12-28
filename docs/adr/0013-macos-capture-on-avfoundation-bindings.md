---
status: "accepted"
date: 2026-11-30
decision-makers: [project owner]
consulted: [spike S3 (#25), roadmap section 9, ADR-0007, ADR-0008, ADR-0011, rust.md, engineering.md]
informed: [contributors]
---

# macOS capture is Garim's own code on the AVFoundation bindings, not nokhwa

## Context and Problem Statement

ADR-0008 chose `nokhwa` behind a `garim-capture` trait if spike S3 showed
it working; a system where nokhwa causes a failure "moves to option 3 by a
new ADR". On macOS S3 measured nokhwa 0.10.11 panicking when a common USB
webcam is asked for 1280x720 at 30 fps or for its highest frame rate, and
opening it only at 160x90; its code pairs a format with another format's
frame-rate range. This is that ADR, for macOS only.

## Decision Drivers

- A camera the user plugs in must open at a useful size without a crash.
- No allocation per frame; a timeout is an error that becomes the neutral
  frame (ADR-0008, invariant 1). crates.io only, no git dependencies.

## Considered Options

1. Capture code of our own on `objc2-av-foundation`.
2. A fixed fork of `nokhwa`.
3. Another crate: `cameras`, `ccap-rs` or `shiguredo_video_device`.
4. Keep nokhwa and work around it.

## Decision Outcome

Chosen option: 1, for macOS; Windows and Linux stay on ADR-0008 until S3's
guest measurements (amended 2026-11-30 by ADR-0016: they move to code of
our own too; by ADR-0017: the trait's view is one BGRA plane at the
output size). OBS and Cap both write their own AVFoundation capture
(`obsproject/obs-studio` `plugins/mac-avcapture`; `CapSoftware/Cap`
`crates/camera-avfoundation`).

- **Where it lives.** A module of `garim-capture` compiled only on macOS,
  (amended 2026-12-03: the module's own floor is macOS 12.0 by a scan
  of the symbols it uses, which no compiler has checked; Garim's Swift
  code builds for 12.3 and the host bundle declares 14.0, because the
  pinned ONNX Runtime library is built for 14.0: `platform/macos/README.md`,
  issue #294). Accepting this ADR amends the rules
  that kept platform code out of that crate: `engineering.md` and
  `CLAUDE.md` (`cfg(target_os)` in `garim-vcam` and `garim-capture`'s
  backends), `rust.md` (`unsafe` FFI glue there too), ADR-0008 and the
  crate's invariant line; the hot-path exception for the backend's
  allocation (ADR-0008, `CLAUDE.md`, `rust.md`) no longer applies on macOS.
- **The trait** hands out a handle to a pooled frame, `PooledFrame` (amended
  2026-11-30): while it is held its bytes and stamp do not change and its
  pool slot is not reused; only dropping it releases the slot. It holds no
  camera buffer; the backend keeps the retained system buffer and its lock
  to itself, and no platform type or `unsafe` appears after the trait.
  Conversion runs on the capture thread into a slot of a fixed pool reused
  across frames: the only copy, no allocation per frame, its cost in
  `BUDGETS.md`. The slot crosses to the consumers; the camera's own buffer
  never leaves the capture thread or reaches the driver.
- **The backend must**: choose size, pixel format and frame rate from one
  device format; turn the Objective-C exception around configuration into
  an error; list formats without configuring the device; report the native
  four-character code as it is; keep one slot, newest wins, with no copy
  before conversion; return an error when no frame arrives within the
  trait's timeout; release the device so a second process sees it free
  within a second; never unwrap on drop; never block forever on the
  permission request; "no permission yet" is an error: the neutral frame.
- **Left to A6's design, with precedent**: which native pixel formats are
  accepted and the error for a device offering none; the timeout values;
  how long the slot may hold a buffer before the capture pool starves.
- **Dependencies** (all `Zlib OR Apache-2.0 OR MIT` or MIT, on the allow
  list): `objc2-av-foundation`, `objc2-core-media`, `objc2-core-video`,
  `objc2-core-foundation`, `objc2-io-surface`, `objc2-foundation` at 0.3;
  `objc2` 0.6 with its `exception` feature, which adds
  `objc2-exception-helper` (a small Objective-C shim built with `cc`);
  `block2`; `dispatch2`. Features are limited to the classes used.

### Consequences

- Good, because format selection, copies, queueing and timeouts follow
  Garim's rules.
- Bad, because Garim owns device quirks on macOS with two cameras to test
  on, a second capture implementation exists beside nokhwa, and
  `garim-capture` now holds `unsafe` FFI and platform modules.
- License consequence: as listed; `cameras` (MIT OR Apache-2.0) is a
  reference for the calls; copied code keeps its header (`THIRD_PARTY.md`).

### Confirmation

A6's tests through the trait ("camera returns nothing", "camera errors or
times out", "no permission" end in the neutral frame); S3's runner on both
cameras against every criterion of ADR-0008, where the size and rate must
match what the system's own tool delivers on that device (S3 read 10 fps
at 1280x720 on the webcam for one of its formats); unplugging, sleep and
wake; `cargo deny check`.

## Pros and Cons of the Options

- **A fork of nokhwa.** Bad: no git dependencies; the defects are in the
  backend's design (configuration on creation, a wrong format label, an
  unbounded queue, a receive that blocks forever), and its unreleased
  0.11 line has the same format bug.
- **`cameras`** pairs format and rate correctly and catches the exception,
  on the same bindings. Bad: it forces BGRA output and labels unknown
  formats BGRA, so the native format is lost, and its queue drops the
  newest frame. These are visible in its source, so no spike was run; A6
  measures our backend with S3's runner instead.
- **`ccap-rs`** pairs correctly, is zero-copy and has a timeout. Bad: a
  vendored C++ library in the build and no dependents.
  **`shiguredo_video_device`** chooses by size only and can block on the
  permission request.
- **Keep nokhwa.** Bad: on the webcam it cannot open 1280x720 at 30 fps,
  by measurement and by its code; other rates at that size were not tried.

## More Information

- S3: `docs/roadmap.md` section 9 and pull request #25. Not verified:
  nokhwa's Windows and Linux backends (S3's guests); that the webcam
  delivers 30 fps at 1280x720 through AVFoundation. Amends ADR-0008 for
  macOS; relates to ADR-0007 and ADR-0011. Crates, versions, licences and
  source lines: `research_notes/가림 캠 필터 공개코드 조사/camera_capture_crates.md`.

## Amendment, 2026-12-02: four members of the capture trait

The capture trait has gained four members, each with a default so that
a backend that cannot provide one compiles unchanged and behaves as
before:

- `access_status()` says whether cameras may be used, as the system
  says now, and never asks; `request_access(on_answer)` says the same
  and, when the system is undecided, asks once for all waiters and
  calls `on_answer` exactly once, from any thread; otherwise drops it
  unused. Default: granted, no call. macOS implements both; Windows and
  Linux report a refusal at `open`, as before. The application asks before it lists any device
  (pull request #200), so the system's prompt can appear on a machine
  with no camera (OBS asks at start-up too,
  `frontend/obs-main.cpp:652-663` at 6b65810).
- `reopener(camera)` gives a handle that asks the backend to release
  that camera's device and open it again inside the same hand-off: the
  receivers stay, the next frame starts a new capture generation
  (ADR-0017), a failure arrives through the receivers as any capture
  error does. The handle only queues, may be called from any thread,
  and does nothing once the camera's drop has begun. Default: none.
  macOS implements it (2026-12-02): the camera's own serial queue stops
  the session, drains its delegate, starts a new capture generation and
  starts again on the same session, for the device with the same unique
  id; when that id is gone, only a request of the user's opens another
  camera, the one a fresh start would open (FFmpeg reads a USB camera's
  id as containing its port, `libavdevice/avfoundation.m` L940 at
  abbe8ec, so a camera moved to another port has another id; no project
  read falls back to another camera, and Garim does only when the user
  asks). A request acts only while no frame has arrived since the last
  error, timeout or reopen; one caused by a device or a permission
  change also waits out an interruption unless the device is known to
  be gone. Windows and Linux follow.
  The same item also says whether a reopen is under way (entered on the
  maintainer's word of 2026-12-02 to proceed, wording to be reviewed):
  from a request until its run decides it is not needed, or, once it has
  acted, until a frame, an error the backend posts, or 4 seconds after
  the restarted session began (libwebrtc on Android reports a camera as
  frozen after 4000 ms without a frame, and does not restart it,
  `sdk/android/api/org/webrtc/CameraVideoCapturer.java` L112 at db2fab0);
  a receiver's own silence check (a timeout, or not found for a device
  gone) does not end it, so a receiver can be handed such an error while
  it still reads as under way: for at most those 4 seconds once the
  reopen has acted, and while a request is queued or running (the
  lookup, `startRunning`) for as long as that takes; within the
  4 seconds a further request does nothing unless the device is known
  to be gone.
  The shape follows OBS on macOS, whose source observes the device's
  disconnection and connection (`plugins/mac-avcapture/OBSAVCapture.m:52-58`
  at 6b65810), closes its device input on removal (`:1185-1218`) and
  opens the same device again on its arrival (`:1141-1183`) while the
  output keeps running; OBS on Linux does the same on the udev event.
  Chromium does not: it ends the track on a capture error and leaves
  reopening to the page (`video_capture_device_avfoundation.mm:575-578,
  1295-1314` at 345b502); Garim has no page to decide, so the
  application's keeper does.

Linux implements it (2026-12-02): the capture thread, which already
outlives its stream, tears the device down, puts a timeout into the
mailboxes and opens again by the one open path. Which device: a
camera's id on Linux is its node path, and a path alone can name
another camera after a replug (OBS reopens by path alone,
`plugins/linux-v4l2/v4l2-input.c` L735-750 at 6b65810, and attaches
to whatever has that number), so the path is checked against what
the last successful open recorded of the camera: `QUERYCAP`'s
`bus_info` and `card` (libwebrtc keys a camera on `bus_info`,
`modules/video_capture/linux/device_info_v4l2.cc` L287-292 at
mozilla-firefox/firefox f8af3e0; the kernel gives it "to distinguish
multiple identical devices", `vidioc-querycap.rst` L74-83) and the
node's sysfs `index` (all nodes of one device share the first two;
udev's by-path name adds the index, `rules.d/60-persistent-v4l.rules`).
A different camera at the old path is opened only to read what it
is (its capability and the formats it lists) and is never configured
or streamed unasked; a camera
that returns under another number or on another port is not
followed (no project read follows a camera to another port); only a
request of the user's opens another camera, the one a fresh start
would open. V4L2 has no interruption, so a request acts whenever no
frame has arrived since the last error, timeout or reopen (the
receivers' timeout marks it, as on macOS) and no reopen is still
warming up. The warm-up is macOS's 4 s, on the same precedents, with
Chromium on Linux disagreeing (it restarts after one 1000 ms poll
timeout, `media/capture/video/linux/v4l2_capture_delegate.cc` L67-69
at be84007); it is not measured on Linux (no physical camera in the
test guests: a hands-on row) and changes with macOS's figure. The
first open has no warm-up, as on macOS. One difference from macOS: a
frame that fails its checks is skipped and counted on Linux, not
reported, so a camera whose every frame is refused reads as being
reopened for the warm-up, then as silent. The fact, its record and
the warm-up constant are kept per backend, word for word the same,
until the Windows half makes a third (then they move to one place).
Two cameras of one model exchanged on one port and node read as the
same camera (the three values are equal): stated, not detected.

Windows implements it (2026-12-02; wording entered on the maintainer's
word of that day to proceed, to be reviewed): the thread that owns the
camera's Media Foundation objects drains the reader (a flush, and no
callback still running), releases the reader, the source and the
activation, puts a timeout into the mailboxes, and builds the whole
device again by the one open path. Chromium rebuilds its engine and
source from the symbolic link (`media/capture/video/win/
video_capture_device_mf_win.cc` L2647-2685, L2758-2796 at 7d89ae6), Qt
makes a new source from the stored link (`qwindowsmediadevicesession.cpp`
L82-90, `qwindowsmediadevicereader.cpp` L42-55 at 9bb9307) and OBS a
new device object (`libdshowcapture/source/dshowcapture.cpp` L47-52 at
c13d4b7); none keeps the source with a new reader. Which device: the
same symbolic link; when it is not listed, only a request of the user's
opens another camera, the one a fresh start would open, and with
nothing listed at all the request fails as not found (a link survives a
replug only with a serial number or in the same port: Microsoft,
"Instance IDs"; Chromium and GStreamer fail when the link is gone, OBS
falls back to a device of the same name). Media Foundation forwards no
interruption to the reader's callback, so a request acts whenever no
frame has arrived since the last error, timeout or reopen and the last
reopen that acted is not still waiting for its first answer; that wait
is the same 4 seconds, counted from the new session's first sample
request (Chromium and OpenCV wait 10 seconds for a first frame,
`video_capture_impl.h` L134, `cap_msmf.cpp` L1835 at 8b5e515; a first
frame slower than 4 seconds costs a further press, never a wrong
picture; the figure is unmeasured on Windows). A callback of the old
reader that arrives late can neither publish nor fail anything: each
session has its own cells and a number that is compared under the
hand-off's lock and in the reader's slot, Garim's own fence (Chromium
clears its callback's observer under a lock only at teardown; no
project read numbers its sessions). A drain that does not end leaves
the camera unusable until Garim restarts, as a close that cannot flush
does (ADR-0016).

- The camera a start opens when the user has chosen none (macOS,
  2026-12-02; the maintainer's decision of that day: "the system's
  default camera where the system names one, else the first listed,
  never Garim Camera, until the camera picker exists"; wording entered
  on their word of that day to proceed, to be reviewed): the system's
  preferred camera (`AVCaptureDevice.systemPreferredCamera`, from
  macOS 13) when Garim's own listing contains it, else the first
  listed. The property weighs the user's preferred camera, "camera
  suspension" and Apple cameras that appear (`AVCaptureDevice.h`), so
  it can name an iPhone used as a Continuity Camera: Apple chooses one
  automatically when it is on a stand, in landscape, with its screen
  off, connected by USB or near (WWDC22 session 10018). It is read
  once per start and not observed: a running camera is not switched (a
  reopen opens the same id; only a user's request opens another
  camera, and then this one). A camera the listing leaves out (Garim
  Camera, Desk View) is never returned. The header asks adopters to
  key-value observe the property and switch their session's input, and
  Apple's sample, FaceTime and WebKit do; Garim departs from that and
  reads it once per start: a switch under a running loop would be a
  reopen with neutral frames and another camera opened without the
  user asking. Following it is left to a later decision. Precedents
  disagree: Apple's Continuity Camera sample (the article "Supporting
  Continuity Camera in your macOS app"), FaceTime (WWDC22 session
  10018) and WebKit
  (`Source/WebCore/platform/mediastream/mac/AVCaptureDeviceManager.mm`
  at apple-oss-distributions/WebKit 2331c43) follow the property;
  Chromium takes the listing's order without suspended cameras,
  reordered by its own stored ranking
  (`media/capture/video/apple/video_capture_device_factory_apple.mm`
  at 4fd1c12); Firefox enumerates in the listing's order and the user
  picks in its permission prompt (5704be9); FFmpeg
  (`libavdevice/avfoundation.m` at 34ea6f7) and GStreamer (05b3780)
  take `defaultDeviceWithMediaType:`, whose header text names the
  built-in camera and says nothing of suspension or of the user's
  preference; OBS (6b65810) opens none until the user picks. Garim
  follows the property because it is the system's stated choice among
  the cameras present. Measured on 2026-12-02: a command-line process
  outside an app bundle, with access granted, read the property as nil
  with cameras listed, where the header says only "If no camera is
  available nil is returned"; such a process opens the first listed,
  so until the host is in its bundle every run opens the first listed
  as before. Not shown by a test (no test opens a device): that the
  wiring reads this property, and what the bundled host reads; both
  are hands-on rows.
- `on_arrival(notify)` asks to be told of cameras that arrive: `notify`
  is called, on any thread and carrying no device, for a camera that
  becomes available and that a listing would list (never Garim Camera).
  Default: `notify` is dropped. macOS implements it with one observer of
  `AVCaptureDeviceWasConnectedNotification` for the life of the process,
  as OBS and Chromium register it (`OBSAVCapture.m` L52-58 at 6b65810;
  `device_monitor_mac.mm` L212-230 at 345b502). Not documented by Apple
  and so assumed, with a check by hand: that the notification reaches
  the application's process, and that cameras already present are not
  announced; a caller must take a call for a camera that was there all
  along. The application turns an arrival into a retry for a start that
  found no camera and into a reopen request for a running loop whose
  camera is gone (the same device only).
  Linux implements it (2026-12-02) by reading, with inotify, the
  directory of persistent names udev keeps for video devices,
  `/dev/v4l/by-path/`, as Firefox's copy of libwebrtc does
  (`third_party/libwebrtc/modules/video_capture/linux/device_info_v4l2.cc`
  at mozilla-firefox/firefox f8af3e0, which watches it for `IN_CREATE`;
  Garim also takes `IN_MOVED_TO` and acts on a link's final name,
  because today's udev writes a temporary name and renames it). OBS,
  Chromium, libcamera and PipeWire learn of a new device from a udev
  monitor, a netlink socket, which ADR-0010 does not name; that way is
  not taken. A new link's target must be `/dev/video<digits>` among the
  nodes the listing reads, and not Garim Camera; the watcher then opens
  that node to ask `VIDIOC_QUERYCAP` (once; again at each attribute
  change while the node refuses it for access), as the listing does and as
  udev's own `v4l_id` has just done (`src/udev/v4l_id/v4l_id.c` L74-83
  at systemd a366433), and closes it before it calls `notify`. It sets
  no format, requests no buffer and starts no stream, so this is not
  "opening the camera" in the sense of ADR-0012's rules 2 and 3;
  whether any camera shows its light on a bare open is hardware and is
  checked by hand. udev makes the link before the seat's access list
  reaches the node: measured in the Ubuntu 26.04 guest as the seat's
  user without group `video`, the node answered `EACCES` when its link
  first existed in 5 of 5 runs and opened 2.5 to 198 ms later (with
  group `video` it opened at once, 12 of 12 on Ubuntu and Debian 13);
  so a node that refuses for access is remembered and asked again when
  the watch on `/dev` reports an attribute change of it (the node
  itself cannot be watched: `inotify_add_watch` needs read access to
  the file; PipeWire watches the node itself,
  `spa/plugins/v4l2/v4l2-udev.c` L96-103 at b7779e8, which fails for a
  node the user cannot read). Checked on the
  real backend in both guests with a listener that counts notices:
  loading the kernel's test camera gives one notice, loading a
  loopback module with Garim Camera and another device gives none,
  and unloading and loading the test camera again gives one more, the
  same for a user in group `video` and, on Ubuntu, for the seat's user
  without it (the Debian guest has no desktop session, so there such a
  user cannot open the node at all and gets no notice). Not reported: a device udev gives no by-path
  name (another program's v4l2loopback device); a camera that was
  present when the watch was placed, or whose link was not seen, and
  only becomes openable later (the access list moving to this user on
  a switch of the active session); cameras present when the
  watch is placed. A USB camera's link was not measured: the guests
  have none.

None of them changes what a frame is or where it goes: an error on any of
these paths is a capture error, and the pipeline answers a capture
error with the neutral frame.

The capture error's kinds, with the W3C Media Capture name each stands
for (entered on the maintainer's word of 2026-12-02 to proceed, wording
to be reviewed by them): `Permission` is `NotAllowedError`; `NoCamera`
is `NotFoundError`, no camera listed; `NotFound` is the camera asked for
not listed at open, or unplugged while running (`ended`; Chromium reads
a device removed while opening as `NotReadableError`,
`third_party/blink/renderer/modules/mediastream/user_media_request.cc`
L933-941 at 28b90ce, and Garim keeps one kind for both); `Busy` is
`NotReadableError`; `FormatNotOffered` is `OverconstrainedError`;
`Timeout` is `mute`; `Other` is `AbortError`. `NoCamera` is made by the
application's source when the backend's device list is empty, after it
has asked for access, and is returned by no backend; if one ever did,
Linux's `Shared::end` (`linux/stream.rs`) would store it as "other".
What an empty list means differs. On macOS: neither of the two listed
device types (built-in wide angle, external), Garim Camera itself left
out, so "only Garim Camera present" is also "no camera". An iPhone used
as a camera is, per the SDK header, in that listing on macOS 14 and
later with no plist key (Continuity Cameras then "report that their
device type is AVCaptureDeviceTypeBuiltInWideAngleCamera"), and Apple's
sample finds it on 13 with these two types; which type it reports on
13, that its arrival raises the connect notification, and when macOS
does not offer it at all are checked by hand. Desk View is a separate
type and so (inferred) not listed. Neither Chromium (`chrome/app/app-Info.plist`
at 2df100c3) nor OBS (`frontend/cmake/macos/Info.plist.in` at 6b65810)
sets the plist key. On Linux (`linux/nodes.rs`): no `/dev/video*` node
is listed; a node is left out when its open or `QUERYCAP` fails, when it
is a metadata node or lacks `VIDEO_CAPTURE` or `STREAMING`, when it is
Garim Camera's own node, or when its path is not UTF-8 (skipping a node
that fails to open follows Chromium's `GetDevicesInfo` and OBS's
`v4l2_device_list`, as cited in `linux/nodes.rs`); `/dev` unreadable lists none. One exception is not
an empty list: when nothing is listed and some node refused with
`EACCES` or `EPERM`, the listing returns `Permission`, which the source
passes on and never reads as `NoCamera`. On Windows
(`windows/owner.rs`): Media Foundation lists no video capture source,
or only sources whose symbolic link cannot be read; a listing that
times out or panics is an error, not an empty list; a source is never
activated while listing. Media Foundation being absent is an error
(`NO_MEDIA_FOUNDATION`), as for `formats` and `open`, and no longer an
empty list (2026-12-02). The Windows
listing does not leave Garim Camera out; that Media Foundation's listing
does not show Garim's DirectShow filter is recorded as measured in pull
request #177, and is to be measured again through the listing itself in
the Windows lane's capture task. The kind follows
the precedents that decide "no camera" from the device list, never from
a failed open: the W3C specification (`NotFoundError` when the candidate
set is empty, `getusermedia.html` at 1eacad8), Chromium (`NO_HARDWARE`
from the enumeration,
`content/browser/renderer_host/media/media_stream_manager.cc` at
28b90ce) and Firefox (an empty list after enumeration, with the oddity
that an OS permission refusal also reads `NotFoundError`,
`dom/media/MediaManager.cpp` at 124a6f5). They split on where the
distinction lives: the W3C names, Chromium's result codes, Firefox,
LiveKit, Jitsi (`NotFoundError` becomes lib-jitsi-meet's `NOT_FOUND`,
shown as "Camera was not found.") and Microsoft's Camera app carry it as
an error name or code; Chromium's camera preview and GNOME Snapshot
(`ViewfinderState::NoCameras`) keep it as a fact or state beside the
error, and Jitsi also keeps `hasAvailableDevices()` beside it; OBS shows
no distinction. Garim carries it as a kind because
the kind is the one value that already reaches the keeper's re-arm rule,
the window and the tray, where a fact beside it would need a change of
`LoopSource::start`'s return type and new fields in the keeper's
`Failed`, `StartError` and the window's `Facts`.

## Amendment, 2026-12-03: a camera the user chose is never replaced by another

`CaptureRequest` is to carry what a reopen for the user's request does
when it finds the opened camera gone, fixed at `open` for the life of
that camera: open the camera a fresh start would open (the behaviour
described above, for a user who has chosen none), or open no other
camera and report `NotFound` through the receivers, as a reopen for a
device's or a permission's cause already does (for a camera the user
chose; the camera picker, not built yet). Reopens for the other causes
are the same under both, and a chosen camera that returns is reopened
by them.

This corrects a sentence above: "no project read falls back to another
camera" was true of the projects read then. The picker's research
found both: OBS opens nothing for a missing device and, on macOS,
switches back when the same id returns; WirePlumber links a stream
with `node.dont-fallback` to nothing ("defined target not found",
`linking.rst` at d7f68f0); Chromium's device ranking, Jitsi Meet,
GNOME Snapshot, Apple's preferred-camera API and WirePlumber's default
substitute another device. Garim's two behaviours are those two, and
which one applies follows whether the user chose the camera.

## Amendment, 2026-12-03: the chosen camera is kept in the settings file as its id and its listed name

Decided by the maintainer on 2026-12-03, asked directly with the
alternatives (id only; name only; nothing kept, the choice lasting until
Garim quits): the camera the user chose is kept in the settings file as
its id AND its listed name, and a start opens it only when the listing
made at that start holds an entry with both. Choosing the default camera
removes the key. It is the one exception to the settings module's own
rule that no key holds a device id; the privacy invariants are about
frames, crops, masks and landmarks and are not amended. The value is
never logged.

The listed name may be the empty string (Windows when the friendly name
cannot be read; Linux when the card field is not UTF-8): since #1027
(2026-12-28) such a camera can be chosen and is stored as its id and an
empty name; only the id must be non-empty. The rule above holds for it
unchanged, on the maintainer's word of 2026-12-28 (asked whether a choice
stored with an empty name should be found again by its id alone, with the
cost that on Linux, where device paths are reused, another camera at that
path would be opened; recommendation no: "그래 아니오로 하자"): when the
device lists a name at a later start, the stored choice reads "not
connected", the neutral frame is sent, and the user chooses again. Nobody
has seen such a camera. Precedent read for the question: Firefox,
Chromium's web path and OBS on macOS and Linux match every choice by id
alone; OBS on Windows by name and path, which Garim follows; "skip the
name only when the stored one is empty" stands in one place,
libdshowcapture's `dshow-base.cpp`, on a path OBS does not reach
(`~/.garim-notes/keep/empty-stored-name-match-plan.md`).

What it costs, as told to the maintainer: the id is in clear in the
file (on Windows it can hold a USB serial number; on Linux it is the
device's path, so the key is the exception to the module's "no path"
as well as to "no device id"; a camera's listed name can hold its
owner's, as a phone used as a camera does); a build that does not know the key carries it
forward on every save, so after a downgrade the value stays until a
build that knows the key chooses the default camera or the file is
deleted; an id can contain the port, and a listed name can change with
the system's language, so a camera moved to another port or listed
under another name is chosen again. One cost found after the decision,
for the maintainer's read: on Linux the settings file is created with
the system's default mode, so with the usual umask other local users
can read it (on macOS and Windows it lies where only the user's account
reads it); Linux is paused, and whether its file should be created
private is decided when it resumes.

## Note, 2026-12-03: a loop on an outdated choice is replaced once no reader is known

A healthy loop that runs on another choice than the stored one is
replaced by a loop on the stored choice once, on every turn of the
keeper for five seconds (`OUTDATED_REPLACE_AFTER`; accepted for now by
the coordinator under the maintainer's delegation, 2026-12-03, for them
to confirm), the window was shown, no capture error stood, no reader
kept the loop and the reader count was a known zero (the source's own
count where it answers one, else the running loop's signals). An unknown
count, or a read that fails, never replaces. The replacement opens the
STORED choice, so "only a user's request opens another camera" holds:
it is the user's pick taking effect late. A pick while an application
reads Garim Camera leaves the loop as it is.

Why five seconds and why a bound at all: a known zero can be a blip (a
browser that stops and restarts its stream reads zero for under a second
on macOS; on Windows a reconnecting consumer reads zero for about a
scan), and acting on the first zero would swap the camera under a
meeting. Waiting costs no light kept on: only the user's own preview
shows the old camera that much longer. WirePlumber and PulseAudio act
on an idle node after 5 s, USB autosuspend after 2 s; WirePlumber treats
a node in error as idle, where Garim does not replace on an unknown
count. Native meeting applications are not measured. Not tried by hand.
