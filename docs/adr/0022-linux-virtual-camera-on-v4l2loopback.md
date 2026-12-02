---
status: "accepted"
date: 2026-12-02
decision-makers: [project owner]
consulted: [spike of track B3 (#106), ADR-0002, ADR-0004, ADR-0010, ADR-0012, ADR-0016, ADR-0017, .claude/rules/linux-vcam.md]
informed: [contributors]
---

# The Linux virtual camera is a v4l2loopback device the host writes, held by a small helper when the host is not running

## Context and Problem Statement

Lane B3 has to give Linux applications a camera named Garim Camera that
shows the covered picture. The research report fixes `v4l2loopback` as
the device (an external GPL-2.0-or-later kernel module, never bundled,
loaded with `exclusive_caps=1`). What was open: how the host feeds it,
in which format, how it learns that an application reads, what a reader
sees when the host stops or is not there (ADR-0004: never a stale real
frame; ADR-0012: Garim Camera is always listed and the host starts when
it is read), who creates the device, and where the code lives.

The spike (#106) measured the module's behaviour in the Linux test
guest: Ubuntu 26.04 on aarch64, kernel 7.0.0-44, `v4l2loopback`
0.15.3-1ubuntu2, `video_nr=10 exclusive_caps=1`, the Rust feeder
`spike_b3`, headless Chromium 158 and headless Firefox 154 (both snaps)
reading through `getUserMedia`, and `v4l2-ctl`. The module's line
numbers below are `v4l2loopback.c` at v0.15.4, whose timer and stream
logic is the same as 0.15.3's.

## What was measured

1. **Feeding.** `open(O_RDWR)`, `VIDIOC_S_FMT` on the output side
   (1280x720, stride and image size filled by the module),
   `VIDIOC_S_PARM` 1/30, then one whole frame per `write`, no
   `STREAMON`: `v4l2-ctl` reads 29.99 frames per second; headless
   Chromium and headless Firefox both list the device by its card
   label, open it at 1280x720 and 30, and deliver 283 frames in 10 s at
   a median interval of 33.3 ms with no frame out of order. No virtual
   display was needed.
2. **Format.** YUYV and I420 (`YU12`) both work in both browsers. The
   colour bars read back exactly as BT.601 limited range in both
   (Chromium attaches no colour space to V4L2 frames,
   `media/capture/video/linux/v4l2_capture_delegate.cc` L1151-1165 at
   a8bc004b). The writer fixes the format: a reader asking for another
   pixel format is refused ("The pixelformat 'YU12' is invalid" on a
   YUYV device); a page asking for 640x480 or 15 frames per second gets
   it from the browser's own scaling and frame dropping, and the device
   format does not change. While any reader holds the device a writer
   cannot change the size (`S_FMT` returns the old format).
3. **Listing.** With `exclusive_caps=1` the device reports OUTPUT only
   until a writer has set a format and written; then CAPTURE (L913-922).
   With no writer process, neither browser can use it, with
   `keep_format` 0 or 1: Chromium lists no video input, Firefox lists
   one and fails to start it, `v4l2-ctl` cannot stream. **The module
   alone cannot show any picture to a new reader.**
4. **One consumer.** While one reader streams (`v4l2-ctl` or Firefox), a
   second (Chromium) fails: `NotReadableError: Could not start video
   source`. (The module's ChangeLog dates the limit to 0.13.0; 0.12 let
   several read.)
5. **When the writer stops.** The module's controls `timeout` (ms) and
   `sustain_framerate`, and an image loaded once through
   `v4l2loopback-ctl set-timeout-image`, decide what a streaming reader
   gets. Writer killed with `SIGKILL`, Chromium reading:

   | `sustain_framerate` | `timeout` | The reader gets |
   | --- | --- | --- |
   | 0 | 0 | nothing; Chromium ends the track 0.95 s later |
   | 1 | 0 | **the last real frame again and again, without end** |
   | 1 | 3000, no image loaded | the last frame for 2.1 s, then the default image (all-zero bytes: green) |
   | 1 or 0 | 3000 or 333, image loaded | the loaded image within the timeout of the last write (239 to 316 ms at 333; 3066 ms at 3000), repeated; the track does not end |

   Firefox with no timeout keeps showing the last real frame and never
   ends the track (10 s observed). A writer that hangs but keeps the
   device open (`SIGSTOP`) is treated the same: the image appears 315 ms
   (at 333) or 2995 ms (at 3000) after its last write. In 30 s of normal
   feeding the image never appeared, at 333 and at 1000, in either
   browser; once, with the guest busy, it appeared at 333 while the
   feeder was alive but late.
6. **Hand-over.** With `timeout` 333 and a loaded image, a reader that
   is streaming when the writer dies gets the image about 320 ms later;
   a second writer that opens the device and asks for the same format
   is granted it at once, and the reader has the picture back within a
   frame, with no track event, in both browsers. The loaded image
   survives the change of writer.
7. **The sleeping host.** A writer that wrote one frame and then idles
   keeps the device listed. Without a timeout Chromium gives up the
   device after about ten seconds (ten one-second waits,
   `v4l2_capture_delegate.cc` L67-69); with `timeout` 333 and an image
   a reader gets the image from 0.4 s after it starts, continuously.
8. **The usage event.** Subscribed with `V4L2_EVENT_SUB_FL_SEND_INITIAL`
   it arrives when a reader starts or stops streaming, also when a
   reader is killed, with `count` 0 or 1, and at once with the current
   state. Ubuntu's package sends it under two ids, upstream's
   `V4L2_EVENT_PRIVATE_START + 0x08E00000 + 1` and
   `V4L2_EVENT_PRIVATE_START` (its source defines
   `V4L2_EVENT_PRI_CLIENT_USAGE_UBUNTU`). Enumeration by Chromium and by
   Firefox, and PipeWire and WirePlumber running, raise no event. The
   event exists from 0.13.0; Ubuntu 24.04 and Debian 12 package 0.12.7,
   which has none.
9. **Privilege.** Loading the module needs root. With it loaded, a user
   in group `video` (the seat's user also has an ACL on the node) sets
   the controls, loads the timeout image, and adds and deletes devices
   through `/dev/v4l2loopback` (`v4l2loopback-ctl add`, exit 0) without
   root. A device added that way without `exclusive_caps` reports
   capture and output together, which Chromium drops
   (`video_capture_device_factory_v4l2.cc` L195-212). Devices are told
   apart by the card label (`QUERYCAP`, and
   `/dev/v4l/by-id/v4l2loopback-<label>-video`); a device another writer
   holds answers `S_FMT` with `EBUSY`. `rmmod` and device removal are
   refused while it is open.
10. **PipeWire** lists no node for the device, fed or not, so a browser
    that takes cameras only from the camera portal does not see it.
11. **CI.** A GitHub-hosted `ubuntu-24.04` runner builds and loads the
    packaged 0.12.7 through DKMS (workflow run 46579714512).
Not measured: Zoom (no aarch64 client), modules older than 0.15,
suspend and resume (the guest has no wake alarm), Secure Boot.

## Decision Drivers

- ADR-0004: when frames stop, a placeholder, never a stale real frame;
  an error never reaches the raw frame.
- ADR-0012: the camera is listed without the host running, and reading
  it starts the host.
- The product never loads a kernel module without the user's action
  (`linux-vcam.md`, ui-spec 10).
- No new dependency, and no code of the module, in the product.

## Considered Options

1. The host alone writes the device; no helper. The camera exists only
   while the host runs.
2. The host writes the device; a small per-user helper holds it when
   the host does not run, shows the "Garim is not running" picture
   through the module's timeout image, and starts the host on the usage
   event. The helper lets go when the host takes over.
3. As 2, but the helper keeps the device for good and passes frames on
   from the host (a second transport between host and helper).
4. A PipeWire `Video/Source` node instead of the kernel device.

## Decision Outcome

Chosen option: 2, with these parts (accepted by the maintainer on
2026-12-02, all six questions below as recommended). Each **hard call**
names its precedents.

**Transport.** The host opens the device read-write and, after `S_FMT`
on the output side and `S_PARM`, writes each frame through the device's
mapped output buffers ("The writer queues mapped buffers" below, which
replaced one whole frame per `write` on 2026-12-02), with
Garim's own V4L2 calls on `uoctl` and `libc` (ADR-0016's method and
crates, which this ADR extends to `garim-vcam`'s Linux side). A granted
format other than the asked one is an error: the host does not write.

Precedents: OBS sets the format and writes
(`plugins/linux-v4l2/v4l2-output.c` L158-212, L309 at 33.0.3) and also
probes `STREAMON` for modules 0.12 to 0.13; pyvirtualcam sets the format
and writes with no `STREAMON` (`pyvirtualcam/native_linux_v4l2loopback/
virtual_output.h` L166-174, L225 at 54f28813); FFmpeg writes per packet
(`libavdevice/v4l2enc.c`). Garim follows pyvirtualcam on the modules it
supports.
How the frames reach the device's buffers is set by "The writer queues
mapped buffers" below.

Every take of the device ends by writing the placeholder into every
frame buffer before the writer counts as feeding: through its mapped
buffers, before the output stream starts (its buffers are allocated uncleared:
added measurement of 2026-12-02), and it sets the module's `keep_format`
control to 0 first (with that control set a reader can stream the last
writer's frames with no writer at all). A take whose priming fails
writes nothing more and closes the device.

While another writer holds the device, `start` fails with
`WaitForDevice` on every pass (about thirty times a second while frames
come) and takes the device on the pass after it is released; a failing
try opens the node, asks its capabilities and format, and closes it:
about a fifth of a millisecond, raising no usage event and no kernel log
line and leaving the holder's readers undisturbed (measured 2026-12-02
in the guest with a script, an upper bound for the writer's own code: a
median of 168 microseconds back to back, 2.4 ms at most; a try holds
one of the module's ten opener slots for that long). The writer keeps
no cadence of its own.

**Format: YUYV, 1280x720, BT.601 limited range, fixed for the life of
the device.** Chromium prefers I420, NV12, then YUYV
(`v4l2_capture_delegate.cc` L75-99); Firefox's libwebrtc I420, YV12,
YUYV, with Motion-JPEG first above 640x480; OBS writes YUYV,
pyvirtualcam I420. Both worked. YUYV is taken because it is what the
largest installed base of consumers has been fed for years (OBS), and
because a chroma sample per pixel pair keeps the cover's edges sharper
than 4:2:0. The size is fixed because a reader locks it (measurement 2)
and the working format is 1280x720 (ADR-0017); a resolution change of
the real camera never changes the device. The conversion from the
working format and its cost get a benchmark and a budget in the
backend's task.

**The placeholder is the module's timeout image; `timeout` is 333 ms,
`sustain_framerate` stays 0.** Whoever opens the device for writing
first sets `timeout` and loads the "Garim is not running" picture (an
own drawing, ui-spec 9) before the first frame; if either fails, it does
not write. With that, a killed, hung or stalled host is replaced by the
placeholder within a third of a second by the kernel module itself, in
both browsers (measurement 5), and no setting of Garim's leaves a stale
real frame. Until that drawing exists (a later UI task), the picture
loaded is the neutral frame, drawn by `garim-vcam` itself (maintainer,
2026-12-02). `sustain_framerate` is left off: with it on and no timeout
the module repeats the last real frame without end, so it is never
turned on. 333 ms is ten frame intervals, the figure the macOS driver
uses (roadmap, lane B); the module's README shows 3000 as its example;
OBS, pyvirtualcam and FFmpeg set none and leave the last frame. Known
cost: a host that stalls for more than a third of a second shows the
placeholder for that time (seen once in the guest under load).

**The helper.** A small per-user program, `garim-camera-helper`
(Rust, in `platform/linux/`), started with the session (a systemd user
unit installed by the package, or the desktop's autostart; the choice is
the installer's task). When the host does not run it holds the device:
it sets the format, the timeout and the image, writes the placeholder
into every frame buffer (Transport), writes nothing after that, and
waits on the usage event. A reader then gets the placeholder at once
(measurement 7). On `count` 1 it starts the host (ADR-0012's "the first
reader starts the host") and closes the device; the host opens it and
asks for the same format; the reader has the picture a frame later
(measurement 6). When the host quits (ADR-0012's rule) the helper takes
the device back. A new reader that arrives in the moment between the
helper's close and the host's open finds no camera; the host therefore
opens the device before it does anything else, and the helper retries
taking it back until it succeeds. How a take writes the placeholder is
in "The writer queues mapped buffers" below. With neither helper nor host running
(the user removed the unit, or logged in on a console) there is no
camera: on Linux "always listed" (ADR-0012) means "while the helper
runs". The helper opens no camera and handles no frame; between helper
and host go a start request and nothing else (ADR-0010: Garim's own
helper).
From the moment it creates or finds Garim's device until it exits, the
helper keeps one descriptor open on it that holds no format and never
streams, so that the module does not free and reallocate the frame
buffers while the helper lives; it primes the device at every take, as
every writer does. The host does not rely on the helper for this: its
own take primes every time.
Precedents: the macOS shape in ADR-0012 (a per-user agent that starts
the host when the reader count leaves zero); `v4l2-relayd` (a daemon
that holds a loopback device and starts its source on the usage event,
the reason Ubuntu carries its event patch). OBS has no helper: its
camera exists only while OBS's virtual camera is started. Option 3 is
not taken because it adds a second frame transport for no gain the
measurements show; option 1 because it gives up ADR-0012 on Linux.

**Amendment, 2026-12-02: when the helper holds the device and when it
lets go.** The paragraph above says the helper starts the host on
`count` 1 and closes the device, and takes it back when the host
quits. Designing it showed three cases that text does not cover: a
host that is already running when a reader comes (started by the user,
or left in the tray), a host slower than the helper's patience, and a
host that dies. The rule the helper follows is:

> The helper holds the writer's stream unless a reader is there and
> either a host is running or the start allowance is running.

- A reader arrives (the count leaves 0): if no host is running the
  helper starts one; in either case it lets the device go and the
  start allowance begins: 10 s. The figure has no outside precedent
  (searched: v4l2-relayd, droidcam2v4l2, Omarchy's camera relay and
  nvidia-broadcast-linux, which each keep the producer in the watching
  process and so never wait for another program to take a device; OBS
  and Webcamoid have no helper). It is the Windows driver's own
  placeholder figure (`platform/windows/src/frame_source.h`,
  `kStartAllowanceMs`), itself not measured, and is to be set with the
  drivers' from the host's measured start-up time (ADR-0012 rule 1). A reader that
  leaves and returns inside the allowance starts nothing more.
- While a reader is there and a host is running, the helper stays
  out, however long the host takes: it never takes the device from
  under a running host.
- "A host is running" is read from the host's one-instance lock
  (ADR-0010): the helper tries a shared, non-blocking lock on that
  empty file and lets go at once. It reads and writes nothing, and a
  host that dies frees its lock through the kernel. Precedent: dpkg's
  front-ends ask whether dpkg runs by probing its lock
  (`lib/dpkg/file.c` `file_is_locked`, `lib/dpkg/dbmodify.c`
  `modstatdb_is_locked`, at d840dfd); apt and Firefox likewise read
  "in use" from a held lock, never from a process id. So between
  helper and host go the start request and this one fact, and nothing
  else.
- The helper takes the device (back) when the rule says hold and no
  writer holds the stream. It learns that without opening the node:
  the module's `state` attribute reads `capture` while a writer holds
  the stream or `keep_format` is set, and the helper reads
  `keep_format` on the descriptor it already has (both measured on
  0.15.0 and 0.15.3). A device left with `keep_format` set and no
  writer is taken, because the take is what clears the control and
  primes the buffers. One window remains: a host's own take closes a
  descriptor before its stream starts, and a helper that wants the
  device at that instant tries once and is refused. It looks again
  when the node is closed by anybody, when the host's lock file is
  closed, and when the allowance ends; after a take that failed, not
  before 2 s (nvidia-broadcast-linux reopens its descriptor on the
  device every 2.0 s after a loss, `video/vcam_monitor.py` L40, L177).
  It has no other timer. Accepted cost: while a writer feeds a device
  on which another program has set `keep_format`, the helper cannot
  tell that writer from the bare control and tries a take every 2 s
  for as long as it wants the device; a try is refused at its first
  call and writes nothing to the device.
- The host is started by a plain spawn of the command the unit names.
  Measured (Ubuntu 26.04): a user service is stopped with its whole
  control group, a detached child included, so the unit the installer
  ships sets `KillMode=process`, as Debian's cron unit does for the
  same reason (`debian/cron.service` L11, `debian/changelog`
  L957-960, at 5109af1). systemd's documentation advises against that
  setting (`man/systemd.kill.xml` L73-81 at v257) and recommends a
  unit per application through the user's service manager
  (`docs/DESKTOP_ENVIRONMENTS.md` L54-66), which would be a call on
  the user's bus that ADR-0010 does not name. What the spawn loses:
  the host is not a unit of its own, and a unit file without that line
  ends the host with the helper.

**Amendment, 2026-12-02: a host rests while the helper holds.** The
paragraph above has the host open the device "before it does anything
else". When the helper holds the device and nobody reads, that take
is refused, and the host must not read it as a failure. The helper
therefore holds a second lock while it is, or is about to be, the
writer (ADR-0010's lock paragraph: `garim-camera-holding.lock`, taken
before its take and released after it has stopped its stream,
unmapped and closed). A host whose take finds the device held looks
at that lock: locked means Garim's own helper holds the device, and
the host RESTS: its start answers without taking, its session reads
as the owner's with no reader, it opens nothing and writes nothing,
and on every later pass it looks at the lock again and takes the
device, by the ordinary take, on the first pass after the helper has
let go; the neutral frame goes first, as after any start. Not locked
means another program holds the device, as before. So between helper
and host go the start request and the two facts the locks tell, and
nothing else. Precedents for the lock order (lock, then act; stop,
then unlock): dpkg takes its locks before it touches its database and
gives them back last (`lib/dpkg/dbmodify.c` at d840dfd, `modstatdb_open`
and `modstatdb_shutdown`); systemd's device-locking convention is the
same order (https://systemd.io/BLOCK_DEVICE_LOCKING/). No project was
found with a holder beside a producer, so none for the resting state
itself (searched: v4l2-relayd, droidcam2v4l2, Omarchy's camera relay,
nvidia-broadcast-linux, OBS, Webcamoid).
What stays open, stated:
- A resting host holds no descriptor and reads no count: "no reader"
  is what it reports, not what it measured. It is wrong from a
  reader's arrival until the helper has let go (one wake of the
  helper's), and for as long as a helper that is alive fails to let
  go; a helper that dies frees its lock through the kernel and the
  host takes on its next pass.
- A host enters rest only from a take that opened the device's node
  and closed it again: that close is what makes the helper look again
  when a reader was already on its placeholder before the host came
  (the host's own lock file usually exists and is not closed, so it
  raises no event). A take refused before any open (the module's
  opener limit) does not rest.
- A host whose window is hidden runs no loop, so nothing calls its
  start: when a reader comes the helper lets go and nobody feeds until
  the window is shown. That is the application's side (ADR-0012 rule
  2: a host in the tray reads the count), not built yet.
- At a hand-over one pass can read "held by another writer": the
  host's refused take wakes the helper, which can have unlocked before
  the host looks; the next pass takes.
- The helper holds its lock for the length of each of its own tries,
  also one that fails (a device whose buffers are busy): a host whose
  refused take lands inside such a try rests for one pass and reads
  "held" on the next, until the helper's try succeeds or it stops
  wanting the device; bounded by the helper's retry period.

**Amendment, 2026-12-02: the helper needs the session's environment
(a stated limit; the helper is not installed until it is settled).**
The locks helper and host share are in Garim's configuration
directory, beside the host's one-instance lock and the settings
(`garim_vcam::helper::locks()`). Other programs keep their
one-instance lock with their configuration in the same way: Chromium
puts `SingletonLock` in its user data directory
(`chrome/browser/process_singleton_posix.cc` at 63777048318f, L769),
qBittorrent its `lockfile` in its configuration directory
(`src/app/application.cpp` at 7502f6cfa6d6, L341;
`src/app/localpeer.cpp` L131-133). That directory follows the
environment (`XDG_CONFIG_HOME`), and the helper starts the host as a
child that inherits the helper's environment. So a helper started
without the environment of the user's session (a user unit whose
manager was not given the session's variables) starts a host that
reads ANOTHER configuration directory than the host the user starts
from the menu: another settings file, so the user's choice of what is
shown when a face is not found is not the one applied, and another
one-instance lock, so two hosts can run and helper and host do not
see each other's locks. The same environment may lack the display's
variables, and then the started host exits. Nothing of this reaches a
user today: the helper is not installed or started for anyone. How
the helper is started so that it has the session's environment, and
how a helper whose environment is not the session's is kept from
starting a host, are decided with the installer (track B3-3, H5) and
before any installation. (A check inside the started host cannot do
it: a child inherits its parent's environment, so the two always
resolve the same directory.)

**Amendment, 2026-12-02: the helper is started by an autostart entry
the user's own Garim writes (the decision the limit above waited
for).** "A systemd user unit ... or the desktop's autostart; the
choice is the installer's task": it is the desktop's autostart, and
Garim ships no unit.
- **The entry is the setting.** `<configuration home>/autostart/
  garim-camera-helper.desktop` exists exactly while the user has the
  start by a reader turned on; off is the default (maintainer,
  2026-12-02; `privacy-invariants.md`, review item 2). Turning it on
  in Garim's window writes the entry and starts the helper; turning it
  off removes the entry. Nothing writes, repairs or rewrites it at any
  other time, and Garim keeps no second record of the choice, as
  KeePassXC (`src/gui/osutils/nixutils/NixUtils.cpp` at 2.7.10,
  L128-131: on is the entry's existence; L141-172) and Nextcloud's
  client (`src/common/utility_unix.cpp` at v3.16.0, L60-65, L75-78,
  L105, L114) do. Against: waybar and Sunshine ship user units
  (`resources/waybar.service.in` L4-6, L14; Sunshine's unit L5, L16);
  a unit gets the user manager's environment, which a session need not
  have given the user's variables (sway-systemd imports a fixed list
  without `XDG_CONFIG_HOME`, `src/session.sh` L42-44), and
  `graphical-session.target` does not start on every desktop.
- **Why this closes the limit.** Measured on GNOME (Ubuntu 26.04,
  Wayland, systemd 259): an entry under the session's configuration
  home is run at log-in with the display's variables and that home; an
  entry under another configuration home is not run; what it started
  is gone after log-out. And the entry's command carries the
  configuration home of the host that wrote it: the helper compares it
  with its own, as directories (device and inode, the test gnulib's
  `SAME_INODE` and the `same-file` crate make: `lib/same-inode.h` at
  v1.0 L38-46; `src/unix.rs` at 1.0.6 L30-33), and exits when they
  differ; the value is compared and never used to find anything. So a
  helper runs only under the configuration home of the Garim the user
  turned it on in, however a desktop came to run the entry (systemd's
  generator reads entries with the user manager's environment at one
  time and runs them at another). No project was found that makes this
  comparison (read: the two above, Solaar, KDE Connect, EasyEffects);
  it is Garim's own.
- **Off is immediate.** The helper watches the `autostart` directory
  and, on an event that names its entry (or on losing the watch),
  looks whether the entry exists; gone, it stops its stream, releases
  its lock and ends. It looks again before every start of a host. The
  parts have precedent: gpg-agent watches its socket's directory,
  filters by name and shuts down when the socket is removed
  (`common/sysutils.c` at gnupg-2.4.7 L1693-1700, L1725-1765;
  `agent/gpg-agent.c` L3198-3205); gnome-session stops a running
  autostarted program when its `if-exists` file goes
  (`gsm-autostart-app.c` at 47.0 L213-239, L466-478); systemd's path
  units take the event as a wake and decide by existence
  (`src/core/path.c` at v257 L38-42, L201-211). The whole (a program
  that ends because its own autostart entry is gone) was not found
  anywhere (code searches for an inotify or file-monitor watch on an
  autostart entry: no hits) and is Garim's own. The four programs read
  that write their own entry (the two above, Telegram, EasyEffects)
  only remove the file; with them what goes on running is the
  application the user sees and can quit, which a helper is not.
- **What the helper does not read.** Only whether the entry exists.
  An entry changed outside Garim (a desktop's own switch writes
  `Hidden=true`) acts at the next log-in; the helper that already runs
  goes on until log-out, and Garim's window says the entry was changed
  outside Garim.
- **A host that cannot run.** With neither `WAYLAND_DISPLAY` nor
  `DISPLAY` the helper starts no host and goes on holding the device.
  After 5 starts within 500 seconds whose host ended with an error
  inside the start allowance it starts no more until that time has
  passed or a host has run (the figures of Sunshine's unit,
  `StartLimitIntervalSec=500`, `StartLimitBurst=5`, L3-4, which limit
  every start; Garim counts only failed ones). A start it declines
  leaves the device held.
- **The unit file is gone**, and with it the `KillMode=process`
  reasoning in the list above: the host is the helper's plain child,
  and both end with the session (measured on GNOME; where systemd's
  generator runs the entry, the host is in the generated unit's
  control group and ends with it).
- **Stated limits.** A desktop that runs no autostart entries (sway,
  Hyprland, river without a runner) starts no helper at log-in; Garim
  then starts it at its own start, and says so. Plasma and sway are
  not measured (hands-on). A home shared by several machines turns
  the start on for each of them that has Garim at the same path, and
  an "off" made on one reaches a helper on another only when that
  helper next looks. Two installations of Garim for one user share
  the one entry: turning it on in one takes it over, turning it off
  removes it for both. A package's removal cannot remove a user's
  entry: `TryExec` keeps a left-over entry from starting anything.
  In a development build nothing is written or started.
  A check of the entry that fails (an `autostart` directory that
  cannot be read) counts as "present": an error must not end a helper
  the user did not turn off; so with such a directory "off" does not
  act at once, and the helper stays as it is until the check works
  again or the session ends. Not verified: whether systemd's generator
  (Plasma's default) reads the quoted `Exec` line as the
  specification's rules do (the entry is tested against those rules
  only; a hands-on row). If it reads the line differently, the
  configuration home the helper is given does not compare equal and
  the helper exits: no helper, nothing started.

What a reader sees while "a reader is there, a host is running, and
nobody is writing" (a host that is starting, or one that hangs): the
reader that is streaming gets the placeholder, and a new reader is
refused, because the module lets nobody stream without a writer. For a
healthy host this lasts as long as its start.

**The writer queues mapped buffers** (amendment accepted by the
maintainer on 2026-12-02). After the take has proved its role, set
`keep_format` to 0 and loaded the timeout image as above, it asks for
the output buffers, maps every one, writes the placeholder into every
one and zeros the bytes after the picture, queues all but the last,
starts the output stream, and queues the last. No reader can stream
before that start (added measurement of 2026-12-02, mapped buffers), and
the last queue starts the module's placeholder timer. Each frame is then
written into the next buffer by index and queued; a buffer is never
queued without being written first, and the writer does not dequeue
(Ubuntu's packaged 0.15.3 mishandles the dequeue; the queue needs
none). A failed copy into a buffer or a failed queue closes the device:
the module's timeout shows the placeholder and the next `start` takes
the device again. If the buffers cannot be had, the take fails or
waits; there is no second way of writing. This replaces "one whole frame per `write`" and the 32 priming
writes. Precedent: `v4l2-ctl --stream-out-mmap` fills and queues all
buffers, then starts the stream (`utils/v4l2-ctl/v4l2-ctl-streaming.cpp`
at 95ad25f6); OBS and pyvirtualcam write per frame (cited above).

**Wake-up: the module's usage event, both ids.** Subscribed with
`SEND_INITIAL`; `count` is read as zero or not zero (0.13 counted
readers, 0.14 and later give 0 or 1). Enumeration does not raise it
(measurement 8), so a browser listing cameras does not start the host.

**One consumer at a time.** With the supported modules a second
application cannot read Garim Camera while a first does (measurement 4).
ADR-0012's reader count is therefore 0 or 1 on Linux. Stated in the
user's documentation; not worked around (a second device per consumer
would need the user to choose devices by hand).

**Minimum module version: 0.15.0.** Below 0.13 there is no usage event,
and 0.13 differs in stream handling (OBS's workaround) and was not
measured. The writer that queues mapped buffers is tested on 0.15.0
(Debian 13's package, on Debian's kernel 6.12), 0.15.3 (Ubuntu 26.04's
package), v0.15.4 and the module's main. 0.15.1 and 0.15.2 stay admitted
and are not measured: there is no system here to run them (on the Ubuntu
guest's kernel 7.0, 0.15.0 and 0.15.1 do not build, `v4l2_fh_add` taking
two arguments from kernel 6.18, and 0.15.2 builds but faults in its own
`vidioc_querycap` on every call). What is known of them is by source:
`vidioc_reqbufs`, `vidioc_qbuf`, `vidioc_streamon`, `buffer_written` and
`check_timers` are textually identical in 0.15.0, 0.15.1 and 0.15.2, so
0.15.0's result speaks for that code; against v0.15.3 the three ioctl
handlers differ in one line each, the opener's lookup (`fh_to_opener(fh)`
became `v4l2l_f_to_opener(file, fh)`), and `buffer_written` and
`check_timers` not at all; the reader gate is the same line in
`vidioc_streamon` (L2039 at v0.15.0, L2045 at v0.15.2). Compared from
the module's tags on 2026-12-02. RPM Fusion for EL 8 and 9 packages
0.15.1. Debian 13, Ubuntu 26.04, Arch and Fedora's RPM Fusion package
0.15; Ubuntu 24.04 and Debian 12 package 0.12.7 (the user needs a newer
module there, from backports or the module's own DKMS package: said in
the documentation). The helper reads the version
(`/sys/module/v4l2loopback/version`) and says so in the app when it is
older. The `inotify` and `/proc` fallback `linux-vcam.md` names is not
built: open and close events do not tell a listing from a reading
(measurement, Q13), and a `/proc` scan would have to poll.

**Who creates the device.** The module is loaded by the user's action
only: the app shows the command (`sudo modprobe v4l2loopback`, and the
two files that make it permanent) and, on the user's click, may run
exactly that through `pkexec`, as OBS does
(`v4l2-output.c` L103-107: `pkexec modprobe v4l2loopback
exclusive_caps=1 card_label='OBS Virtual Camera'`); Webcamoid writes the
`modules-load.d` and `modprobe.d` files through `pkexec`. With the
module loaded, the helper creates Garim's own device through the control
device (`V4L2LOOPBACK_CTL_ADD` with `exclusive_caps` and the label
"Garim Camera"), which needs group `video` and no root (measurement 9),
finds it again by its label, and never touches a device with another
label (RPM Fusion's package, for one, creates "OBS Virtual Camera" at
boot). A user outside group `video` and without the seat's ACL is told
so.

**What the device is created with (amendment, 2026-12-02).** Garim gives
every value of the module's configuration itself: exclusive caps, the
label, 4 buffers, 10 openers, a maximum of 8192x8192, no fixed number.
Four of its fields, when left at zero, do not get a fixed default: the
module fills `max_buffers`, `max_openers`, `max_width` and `max_height`
from the options it was loaded with (`v4l2loopback.c` v0.15.4,
`DEFAULT_FROM_CONF` L2771-2775, applied to them at L2793-2800).
Measured on 0.15.3: with the module loaded under `max_buffers=1 max_width=640
max_height=480 max_openers=1`, a device added with every field zero
has exactly those limits, and with the values given it has Garim's.
What Garim's take does on a device with one such limit (measured,
0.15.3, devices made with `v4l2loopback-ctl add`): at 1 opener the
take's start is refused, every time; at a maximum width of 640 or a
maximum height of 480 the start answers "wait for the device" for good,
as if another writer held it; at 1 buffer the take succeeds, on the one
buffer that tears most. The device tests create Garim's device under
those load options and find Garim's values (0.15.3 and Debian 13's
0.15.0), and fail when any one of the four fields is zeroed. 10 openers
and 8192x8192 are the module's own stock defaults (L201, L240, L245).

**Four buffers.** The programs that create loopback devices were read
and are not followed in the value. `v4l2loopback-ctl add`
(`utils/v4l2loopback-ctl.c` v0.15.4 L1248-1254, L555-579), OBS Studio
33.0.3 (`plugins/linux-v4l2/v4l2-output.c` L103-107), Webcamoid 9.4.0
(`vcamv4l2lb.cpp` L702-707) and AJA's `ntv2vcam` (libajantv2 b0b992e,
L1045-1051) leave the count to the load option, 2 unless the user
changed it; opticd (19c0da5, `src/v4l2loopbacksink.cpp` L41-50) and
Droidian's droidcam2v4l2 (117205b, `src/droidcam2v4l2.c` L91-99) ask
for 1. Garim asks for 4, for three reasons.
- Tearing. With the writer cycling mapped buffers at 30 frames a
  second, torn frames of 150 read, three runs each (0.15.3, the Ubuntu
  guest, which is noisy: tears came in runs where the writer stalled
  and caught up):

  | Buffers | Reader that takes each frame at once | Reader that is slow to take it |
  | --- | --- | --- |
  | 1 | 55, 3, 0 | 59, 27, 7 |
  | 2 | 2, 0, 3 | 17, 20, 12 |
  | 4 | 0, 0, 1 | 2, 1, 0 |
  | 8 | 0, 0, 0 | 0, 0, 0 |

  A torn frame is part one of Garim's pictures and part the next: a
  matter of picture quality, not of the cover.
- Readers are built for 4. The module cuts a request to the device's
  count and grants a second owner the first owner's count whatever it
  asked (`vidioc_reqbufs` L1668-1669, L1736-1738), and Garim has its
  buffers first, so a reader is granted the device's whole count.
  libwebrtc, Firefox's V4L2 path (mozilla-firefox/firefox f8af3e0,
  `third_party/libwebrtc/modules/video_capture/linux/video_capture_v4l2.cc`
  L362-377 with the constant 4 at `video_capture_v4l2.h` L37), maps at
  most 4 buffers and then indexes them by the number `DQBUF` returns
  (L463-474); on a device of more than 4 it would be handed numbers
  past what it mapped (read in the two sources, not measured). Chromium
  (1466127, `v4l2_capture_delegate.cc` L58-63) and OBS's capture
  (`v4l2-helpers.c` L108) ask for 4 too.
- A reader that lags is served oldest first within the granted count
  (`get_capture_buffer` L1966-1982): at most about 133 ms behind at 4,
  267 at 8.
Cost: 4 buffers of 1,843,200 bytes each (1280x720 YUYV; the module
rounds each up to whole pages), about 7.4 MB of kernel memory while the
device has buffers, against about 3.7 MB at 2; one take 4.8 to 13.3 ms
at 4 (0.15.3, five takes; 3.8 to 6.1 at 2 and 8.1 to 20.9 at 8 in the
same run). A device Garim finds and did not create
keeps the count it has. Garim never asks for more than the module's
array of 32: modules before v0.15.4 do not check a larger request and
index past it (kernel log on 0.15.3, measured with 64; v0.15.4 clamps
at L2806).

**Two creators.** The module accepts a second device with the same
label (measured). Garim's creator looks for the label first, and only
when there is none opens the control device, takes a non-blocking
exclusive file lock on it, looks again, and adds; a process that finds
the lock held does not create. The lock is advisory and keeps Garim's
own processes apart (two users' helpers, or an autostart entry beside
the unit); the convention is the one systemd documents for block
devices (https://systemd.io/BLOCK_DEVICE_LOCKING/), used here by
analogy. Measured on the control device on 0.15.3 and 0.15.0. The lock
does not stop another program from making a device with Garim's label.
When more than one device carries the label, Garim takes none of them
and creates none: the creator reports the label as ambiguous with the
count, and the writer's take refuses as it already does for two nodes,
until the user has removed the extra device.

**Who may create.** The control device is `root:video 0660` by the
module package's udev rule and has no access list for the seat's user
(measured, Ubuntu 26.04): a seat user outside group `video` can write
a device that exists and cannot create one. For 7 to 19 ms after a
device is added its node answers `EACCES`, until udev has applied the
group (measured, 10 devices).

**Where the code lives.** `crates/garim-vcam/src/linux/`: the
`VirtualCamera` implementation (the writer, whose reader signal comes
from the module's usage event), with the own V4L2
definitions (structs, request numbers, the module's event id and
control ids, each asserted against the header's values as
`garim-capture/src/linux/sys.rs` does; numbers and layouts only, no
text of the module). `platform/linux/`: the helper (a Rust binary that
uses `garim-vcam`'s Linux side), its unit file (removed on 2026-12-02: the helper is started by an
autostart entry, see the amendment in "The helper"), and the spike.
`uoctl` and `libc` become Linux-only dependencies of `garim-vcam`.
The `CameraUsageMonitor` of ADR-0012's rule 4 (which other cameras are in
use) is not the module's event, which counts Garim Camera's own readers;
how it is read on Linux is decided when that step is planned (corrected
2026-12-02: the first text named the event for both).

**PipeWire** is a later, separate transport (a `Video/Source` node), as
the roadmap already orders it: applications that take cameras only from
the portal (Flatpak browsers) do not see the kernel device (measurement
10; PipeWire issue 3659).

### Consequences

- Good: a dead, hung or stalled host is covered by the kernel module
  within a third of a second without any Garim process running.
- Good: no second frame transport and no privileged helper.
- Bad: one consumer at a time.
- Bad: without the helper running there is no camera; with it there is
  a moment at hand-over in which a new reader finds none.
- Bad: older distributions need a newer module than they package.
- Bad: only applications that read V4L2 devices directly see the camera
  until the PipeWire node exists.
- Bad, reduced: the module allocates its frame buffers uncleared
  (reported, <https://github.com/v4l2loopback/v4l2loopback/issues/678>;
  still so in its main at d4af902). Garim's writer fills every buffer
  before it starts the output stream, and while `keep_format` is 0 the
  module lets no reader stream before that, so from the moment the
  take has cleared that control a reader that streams is not handed
  memory Garim did not write. What remains:
  - If another program left `keep_format` set, a reader can stream
    what that program left (its last frames, measured; or uncleared
    memory if it left no buffers, read in the source) until Garim's take clears the
    control; it could before Garim came, too. The take does not clear
    it earlier, because it writes no control before it has proved the
    device is its own to write.
  - A program that requests, maps or dequeues the device's buffers
    itself, without starting a stream, can begin to do so only
    between the take's `S_FMT` and its fill (milliseconds; once per
    life of the helper while it keeps its descriptor on the device).
    One that maps in that window keeps what it mapped, unwritten
    memory, which on a machine that captures can be a raw camera
    frame, for as long as it holds the map; Garim's takes wait (the
    buffers are busy) until it lets go. No ordinary camera client does
    this.
  - When another opener already owns buffers, the module grants their
    count, which can be below the device's own; the buffers beyond
    the grant are never written by Garim, as with `write` before.
  - A reader can get a frame torn between two of Garim's own pictures
    or a picture and the placeholder (it lags a whole ring, or copies
    while the module writes the placeholder); likelier with 1 or 2
    buffers. Every byte of such a frame comes from one of Garim's
    covered pictures or the placeholder.
- Bad: while the helper runs, it holds the device open, so the module
  cannot be unloaded and Garim's device cannot be removed (measurement
  9; again on 2026-12-02 for a read-only descriptor: `EBUSY`, "Module
  v4l2loopback is in use", and nothing tells the holder that somebody
  tried); the helper must be stopped first. A host that keeps a
  descriptor on the device for its reader watch will do the same.
- Bad: at a hand-over the device has about five openers by count of
  the parts, not measured (the helper's descriptor, the reader, the
  host's writer and its image descriptor, a browser's or WirePlumber's
  probe), and a host's reader watch will be one more. A device
  somebody made with fewer cannot be served; Garim's own has 10.
- Bad, until the app can be started by a reader without a window and a
  host in the tray reads the count (ADR-0012 rule 2): a host left in
  the tray does not take the device when the next reader comes, so
  that reader stays on the placeholder; every start by a reader opens
  the window; and, until the transport knows the helper from another
  writer, a host the user opens while nobody reads says it cannot send
  the picture to Garim Camera. The helper is not installed for users,
  nor started on a user's machine, before both exist.
- License consequence: none. The module stays an external dependency;
  the product takes numbers and layouts from its source and from the
  kernel's header, and no text.

### Confirmation

The roadmap's driver requirements, as lane tests against a real module
(`timeout` and image set by the code under test): the placeholder is
what a reader gets with only the helper running; within the timeout
after the writer is killed, and after it is stopped; while the host
warms up; a reader that connects before the first processed frame gets
the placeholder, then the picture; a killed writer leaves no frame
after the placeholder appears; the format a reader gets is the fixed
one whatever it asks. They need the module: in the Linux test guest,
and in CI on a hosted runner that builds the module from an upstream
0.15 tag through DKMS (the packaged 0.12.7 loads there but lacks the
event; measurement 11). The maintainer chose the hosted job (2026-12-02). Pure parts
(format negotiation, the event's decoding, the hand-over state machine)
are unit-tested on scripted devices on every system. Wake from suspend
is checked by hand.

After a hand-over (another writer's 3 frames, every descriptor closed),
the first frames a reader gets after Garim's take are the placeholder,
at 8 buffers, at the module's default and at 1
(`no_unwritten_frame_after_a_hand_over` and its two variants). A
reader's stream is refused until the writer's stream starts, with and
without exclusive caps (`no_reader_streams_before_the_writers_stream_starts`),
and a reader streaming across a hand-over gets only Garim's bytes and
the placeholder in time
(`a_reader_across_a_hand_over_gets_only_garims_bytes_and_the_placeholder_in_time`).
What stays untestable is stated under Consequences: a program that maps
or dequeues in the milliseconds of a take cannot be hit
deterministically, nor a `keep_format` another program left on a device
holding uncleared memory.

## What the maintainer decided (2026-12-02)

Each was put as a question with its alternative; the maintainer
accepted all as recommended.

1. **One consumer at a time on Linux** is accepted and said in the
   user's documentation. Not taken: a second device per consumer.
2. **`timeout` is 333 ms.** Not taken: 1000 ms (up to a second of stale
   picture when the host stalls, against a placeholder shown for a
   stall longer than a third of a second). Dated 2026-12-03: on macOS
   and Windows a host that is alive and late is to re-send its last
   frame itself for up to a second (ADR-0004's amendment of that day);
   that is not built for Linux (issue #327), and the module's `timeout`
   stays 333 ms.
3. **The per-user helper** holds the device when the host is not
   running and starts the host on the usage event; "always listed"
   (ADR-0012) means "while the helper runs" on Linux. Not taken:
   option 1, no camera unless the app runs.
4. **The minimum module is 0.15.0**; there is no `inotify` or
   `/proc/*/fd` fallback for wake-up. Ubuntu 24.04 and Debian 12 need a
   newer module than they package. Not taken: supporting 0.12, which
   has no usage event.
5. **CI**: a hosted job builds the module from an upstream 0.15 tag and
   runs the device tests. Not taken: the guest only.
6. **Loading the module**: the command is shown, and `pkexec modprobe`
   is offered on the user's click. Not taken: the shown command only.

Decided later the same day, on the added measurement of the uncleared
frame buffers:

7. **The residue is accepted, narrowed** (reworded on 2026-12-02, when
   the writer that queues mapped buffers had merged and its device
   tests had passed, as the amendment of that day set). The module
   allocates its frame buffers uncleared (reported to its project).
   Garim's writer fills every buffer before it starts its stream, so
   once its take has cleared `keep_format` a reader that streams is not
   handed memory Garim did not write: in the device tests on 0.15.0
   (Debian 13's package), 0.15.3 (Ubuntu's), v0.15.4 and the module's
   main; 0.15.1 and 0.15.2 are admitted and not measured. What remains
   is named under Consequences and in `privacy-invariants.md`: another
   program's `keep_format`; a program that requests, maps or dequeues
   the buffers itself during a take; the buffers beyond a reduced
   grant. This is a stated weakening of the cover invariant; its part
   about uncleared memory lasts until the module clears its buffers at
   allocation. Not taken: no Linux virtual camera until then.

## Added measurement (2026-12-02): loading the timeout image with own calls

In the Linux test guest (module 0.15.3): after the writer has set its
format, `timeout` to 333 and the control `timeout_image_io` to 1, the next
open of the device is the image's descriptor: `S_FMT`, `REQBUFS` (one mmap
buffer), `QUERYBUF`, `mmap`, the picture copied in, `QBUF`, close. A plain
`write` on that descriptor fails with `EBUSY`. The image's descriptor can
be told from a writer's (`VIDIOC_ENUM_FMT` on the capture side succeeds
only on the image's). Between setting the control and opening, another
program's open would become the image's descriptor instead: the backend
proves the role of each descriptor and writes nothing when in doubt. This
adds a mechanism to what the ADR decides and changes none of its
decisions.

## Added measurement (2026-12-02): frame buffers are allocated uncleared

Found by the writer's device tests on the real module (Ubuntu 26.04
aarch64 guest, kernel 7.0.0-44, v4l2loopback 0.15.3): after a
hand-over (the last opener closed, a new writer took the device) a
reader that started right after the new writer's first frame was
handed a frame part of which no writer had written when it was read.
With a writer that fills every byte with one value at 640x480 YUYV,
327,680 of the first frame's 614,400 bytes were unwritten (zeros
there) in four of five runs, and 262,144 in the fifth.

The cause, in the module's source (`v4l2loopback.c` at v0.15.4;
`allocate_buffers`, `free_buffers`, `prepare_buffer_queue`,
`start_fileio` and the close path are the same in 0.15.0, and
`get_capture_buffer` differs there only in locking and a bounds
check):

- The frame buffers are freed when the last descriptor on the device
  closes while `keep_format` is 0 (`v4l2_loopback_close` →
  `free_buffers`) and allocated again
  by the next writer's `S_FMT` with `vmalloc`, uncleared
  (`allocate_buffers`: "FIXME: set buffers to 0").
- The write position is not reset across that (only when the device
  is created), and `prepare_buffer_queue` maps positions written
  before the reallocation onto buffers of the new allocation; a new
  reader starts at a position from before it (`get_capture_buffer`).
- The device becomes readable when the writer's first `write` begins
  (`start_fileio` takes the stream token before the frame is copied),
  so no sequence of `write` calls can fill every buffer before a
  reader may stream.
- The module also lets any process that can open the device map the
  frame memory and read it without holding a format or a stream
  (`v4l2_loopback_mmap`), before a writer has filled it and including
  buffers beyond the count in use.
- Each buffer is rounded up to whole pages (`allocate_buffers`:
  `PAGE_ALIGN`). 1280x720 YUYV is exactly 450 pages of 4 KiB; with 16
  KiB pages 8 KiB per buffer, and with 64 KiB pages 56 KiB per buffer,
  lie after the picture and are not written by a `write` of the frame.

What the unwritten memory holds depends on the kernel: zeros where
new allocations are zeroed (`CONFIG_INIT_ON_ALLOC_DEFAULT_ON=y`:
Ubuntu's default kernel, measured; other distributions' kernels were
not surveyed), which in YUYV is a dark green picture; otherwise
whatever the freed pages held.

Measured with the writer priming the device (below): a device with 8
buffers, three frames written by another writer and every descriptor
closed, then Garim's writer taking the device and writing nothing
more, then a reader reading three frames. Without priming the device
does not stream at all; with 2 priming writes the reader got three
frames of zeros; with 32 it got the neutral frame three times. A take
with its 32 priming writes took 2.8 to 7.2 ms (five takes).

Measured with a third process holding the node open (no format, never
streaming) across the hand-over: no unwritten byte in any frame, in two runs of two; without it, the
partly unwritten frame in two runs of two. While any descriptor is
open the module does not free the buffers on close
(`v4l2_loopback_close`), and a writer's `S_FMT` of the same size keeps
them (`allocate_buffers`: "keep existing"); clearing `keep_format`
from 1, or a format of another size, still frees or reallocates them.

The module's issue tracker has no report of this (searched
2026-12-02). Mapped output buffers that are all filled and queued
before the stream starts would close the window for readers that
stream (`vidioc_streamon` refuses a reader's stream until a writer holds the
output stream, with `keep_format` 0, which the writer sets; `v4l2-ctl --stream-out-mmap` fills, queues
all, then starts: `utils/v4l2-ctl/v4l2-ctl-streaming.cpp` at
95ad25f6); measured since: see "Added measurement (2026-12-02): writing
through mapped output buffers".

## Added measurement (2026-12-02): writing through mapped output buffers

Accepted by the maintainer on 2026-12-02 with the decision "The writer
queues mapped buffers" above.

Guest: Ubuntu 26.04 aarch64, kernel 7.0.0-44. Builds: the distribution's
0.15.3 (its dkms source), and v0.15.4 (0f9ee86) and main (d4af902) built
from <https://github.com/v4l2loopback/v4l2loopback>. 1280x720 YUYV.
Each row says how often and on what it was measured.

**Why it can work (read in the source).** A reader's `STREAMON` is
refused with `EIO` until a writer holds the output stream, while
`keep_format` is 0 (`vidioc_streamon`, L2075-2076), with and without
exclusive caps; on a device with exclusive caps `QUERYCAP` also
announces no capture until then (L913-922), which keeps ordinary
programs from trying. A writer that calls `write` takes the output
stream when its first `write` begins (`start_fileio`, L2448-2451),
before any buffer is whole; a writer that queues mapped buffers takes
it in its own `STREAMON` (L2082-2085), which it can call after it has
filled every buffer.

| What | Result | Runs, build, buffers |
| --- | --- | --- |
| After a hand-over (an earlier writer wrote and closed), a reader starting at once; the writer maps, fills and queues all buffers, then `STREAMON`, then queues by index in a cycle | every frame wholly the writer's | 10 of 10 on 0.15.3; 3 of 3 on v0.15.4; 3 of 3 on main; 8 buffers |
| The same with one frame per `write` and no priming | the first three frames wholly unwritten | 10 of 10 on 0.15.3; 1 of 1 on v0.15.4 and on main (issue 678 is not fixed in main at d4af902); 8 buffers |
| A reader tried at each step of the mapped take (after `S_FMT`; after the maps; after the fill; after `QBUF` of all but one; after `QBUF` of all) | no frame at any step; after the writer's `STREAMON` the writer's frame | 1 run with exclusive caps, 1 without; 0.15.3; 8 buffers |
| `DQBUF` then `QBUF` instead of queueing by index | starves the reader on Ubuntu's packaged 0.15.3 (0.15.3-1ubuntu2: its `vidioc_dqbuf` removes the buffer from the module's list, `list_del_init`, and then answers `EFAULT`; the module's own v0.15.0 to v0.15.4 move it to the list's tail instead); works on v0.15.4 and main | 2 runs each |
| 150 frames at 30 a second, 300 at 120 | no torn, repeated or out-of-order frame, with `write` or with the cycle; sent far faster than read, both tear | 1 run each; 0.15.3; 8 buffers |
| The timeout image, loaded as now, with the mapped writer paused 1.5 s | the reader got the image and nothing else; the module copies the image into a ring buffer, so a buffer queued again unwritten carries it | 2 runs; 0.15.3; 8 buffers |
| A take that then sends nothing; a reader (`v4l2-ctl`, which waits with `select`) started after it | one writer frame, then the image about every 333 ms, whether the last buffer is queued before or after `STREAMON` | 1 run each at 8 and 2 buffers in both orders, and at 1 buffer; 0.15.3 |
| A reader streaming across a hand-over between two mapped writers, the second sending nothing for 0.8 to 2.5 s | the second writer's primed frames at once, then the image; largest gap 0.34 to 0.53 s; the take never failed | 57 runs (51 at the module's default of 2 buffers, 6 at 8); 0.15.3 |
| In those 57 runs: a frame that was not wholly one writer's or the image | one frame in one run (2 buffers); what it was made of was not recorded; none in the 52 later runs that record it | as above |
| `keep_format` left at 1 by another program | a reader got that program's frames before the take and after the take's `S_FMT`; nothing from the moment the take set the control to 0 until its `STREAMON` | 1 run; 0.15.3; 8 buffers |

With the product's own writer (`LoopbackCamera`) and its device tests,
0.15.3, one run each:

| What | Result | Buffers |
| --- | --- | --- |
| After a hand-over, a reader starting at once | no unwritten frame | 8; the module's default; 1 |
| A reader streaming across a hand-over, the second writer sending nothing for 2 s | only Garim's bytes and the placeholder; largest gap 344 ms | the module's default |
| A reader's `STREAMON` before the writer's stream starts | refused with `EIO`, with and without exclusive caps; accepted after it | the module's default |
| A reader blocked in `DQBUF` across a take that sends nothing | the placeholder | the module's default |

The same device tests on v0.15.4 (0f9ee86) and on main (d4af902), built
from the module's repository and loaded in place of the packaged one:
all pass, as on 0.15.3 (16 rows each; the placeholder's gap after a
writer stops 331 to 345 ms across the three builds). The row with a
reader streaming across a hand-over, which checks every byte the reader
got, passed 100 times of 100 on 0.15.3 (largest gap 336 to 345 ms): no
byte that was not one of the two writers' or the placeholder's. v0.15.2
could not be run (above), nor v0.15.1.

On Debian 13 (13.8, kernel 6.12.118+deb13-arm64, `v4l2loopback-dkms`
0.15.0-2, a second guest with 2 processors), the same device tests: all
16 rows pass (2 raw-call rows: a reader's `STREAMON` refused with `EIO`
before the writer's stream starts, with and without exclusive caps, and
accepted after; a reader blocked in `DQBUF` across a take gets the
placeholder; 14 camera rows, among them no unwritten frame after a
hand-over at 8 buffers, at the module's default and at 1, and
`keep_format` left set not stopping the take); the placeholder's gap
after a writer stops 342 to 369 ms. The row with a reader streaming
across a hand-over, which checks every byte the reader got, passed 100
times of 100 (largest gap 352 to 465 ms). No kernel fault.

Queueing the last buffer after `STREAMON` instead of before it made no
measured difference: a reader blocked in `DQBUF` across a take got the
placeholder with either order (3 runs of 3 with the last queue first),
because a reader's own wait starts the module's timer (`can_read`). The
order is kept because it costs nothing and does not rely on the reader.

One take (`start` on a free device), 0.15.3, five takes each: 1.8 to 7.0
ms at the module's default of 2 buffers; 5.2 to 58 ms at 8 buffers.
On Debian 13 with 0.15.0, five takes: 1.5 to 4.1 ms at the default of
2 buffers.

Read in the source and not measured: `QUERYBUF` gives the page-rounded
length (`PAGE_ALIGN(sizeimage)`, L2585, L2661), so a mapped writer can
write the bytes after the picture that no `write` reaches on kernels
with 16 or 64 KiB pages (the guest has 4 KiB pages). `QBUF` stops the
module's timers and they restart only once a writer holds the stream
(`buffer_written` L1823-1824, `check_timers` L2715-2716), so a buffer
queued after `STREAMON` starts the placeholder timer by itself, where
buffers queued only before it leave that to a reader's next wait.

## More Information

- Spike tools and their README: `crates/garim-vcam/examples/spike_b3.rs`,
  `platform/linux/spike/` (#106).
- v4l2loopback: <https://github.com/v4l2loopback/v4l2loopback/blob/v0.15.4/v4l2loopback.c>
  (capabilities L913-922; format lock L1105-1145; timeout image
  L1979-1994, L2642, L2713-2766; usage event L818-825, L2147-2202;
  write L2498-2540; control device L3037-3100).
- OBS: <https://github.com/obsproject/obs-studio/blob/33.0.3/plugins/linux-v4l2/v4l2-output.c>.
- pyvirtualcam: <https://github.com/letmaik/pyvirtualcam/blob/54f28813bb80220a2043bd4efbc562e08495f020/pyvirtualcam/native_linux_v4l2loopback/virtual_output.h>.
- Chromium: `media/capture/video/linux/v4l2_capture_delegate.cc`,
  `video_capture_device_factory_v4l2.cc` at
  a8bc004b0cc8507fc504e4c1b0487a503f0ddaf1.
- Firefox: `third_party/libwebrtc/modules/video_capture/linux/video_capture_v4l2.cc`
  at 229b0fef85ef8368b75234ec925db75fa0d1c2ad.
- PipeWire issue 3659: <https://gitlab.freedesktop.org/pipewire/pipewire/-/issues/3659>.
- Relates to ADR-0002, ADR-0004, ADR-0010, ADR-0012, ADR-0016, ADR-0017.
