---
status: "accepted"
date: 2026-11-30
decision-makers: [project owner]
consulted: [docs/ui-spec.md sections 6, 7, 9, 10; roadmap task 0.8; ADR-0005, 0008, 0010, 0011]
informed: [contributors]
---

# Garim Camera is always listed; the host starts when the camera is read and quits when it is not

## Context and Problem Statement

`docs/ui-spec.md` section 10 lists behaviour no ADR decides (items 1 to 5
and 8): what an application sees when Garim is not running, who starts the
host, when the camera is let go, how use of another camera is noticed,
wake, and start at login. The maintainer asked on 2026-11-30 that the tray
program appear when the camera is used, leave by itself afterwards, and
stay when started by hand.

## Decision Drivers

- Invariant 1: start-up, wake and errors send a neutral frame. The real
  camera is open only while needed (ADR-0008: one second).
- Nothing of Garim runs when nobody uses it, where the system allows.

## Considered Options

Who starts the host: (a) on demand, when an application reads the camera;
(b) resident from login, sleeping; (c) only by hand.

## Decision Outcome

Chosen option: (a), as ui-spec 10.2 says. Decided now: the rules below
and both macOS shapes; the spike only picks between them.

1. **Always listed** (macOS, Windows; Linux: B3). The driver shows two
   pictures of its own: the neutral frame while a start is under way, and
   "Garim is not running" (ui-spec 9) when the start-up allowance ended
   without a host frame or no start is under way. That picture is made at
   build time from the fluent strings by lane A4, one per shipped language,
   chosen by the locale the driver sees. The allowance is a driver
   parameter owned by B1 and B2, set from the start-up time phase 2 now
   measures (roadmap); until then their tests take it as a parameter.
   [2026-12-27, two changes (maintainer, 2026-12-27: "전부 권고대로 진행", to the rule and the picture as they were put to them; entered by the coordinator; wording to be reviewed by them): (a) THE PICTURE HAS NO
   WORDS: the app icon and a camera-off glyph on the neutral frame's grey,
   ONE picture for every language, committed as a file and made by lane
   A4's generator (`assets/not-running/not-running.png`; a driver decodes
   it and draws nothing itself); no locale is read by a driver (measured: the macOS
   camera extension sees the system-wide language, not the user's; OBS's
   placeholder carries no text either). (b) ON macOS "a start is under
   way" is counted, since the extension has no other sign of a host than
   a fed frame: the neutral frame while within the start-up allowance
   counted from the latest of a host frame, a reader's stream start (the
   reader count leaving zero) and a wake seen by the source stream's own
   ticks; the picture otherwise. So a resident Garim never shows the
   picture at the start of a call or after a wake; with Garim not running
   the picture comes one allowance late. THE ALLOWANCE ON macOS IS 10 s (entered by the coordinator on 2026-12-28 from the macOS lane's design and measurements; wording to be reviewed by the maintainer): on macOS 26 on an M1 the time from a reader's open to the first fed frame was about 5 s for a host that launchd starts cold (with the host half as built: 3.5 to 3.9 s from the reader application's own launch, 1.8 to 1.9 s from the extension's post to the sink session in two warm starts) and under 1 s for a resident one; a slow camera's open of 4 to 8 s was seen once. Not covered, a stated limit: a cold start meeting a slow camera (about 13 s), where a Garim that is starting would show the picture until its first frame. The Windows filter's same number (`kStartAllowanceMs = 10000`) is unmeasured by its own comment. The macOS camera extension shows the picture from its version 1.0.3 (the file is an input of the extension's digest from then on; a picture that cannot be loaded is the neutral frame). ON WINDOWS (2026-12-28; #163's Windows half; ADR-0021's amendment of that day) the filter shows the picture too: the neutral frame while the run's latest sign that a host may feed soon is less than 10 s ago, the picture otherwise; with no Garim at a reader's open the picture shows at once (macOS: after 10 s); the Windows figure of 10 s is not measured against real starts; a picture that cannot be loaded has no run-time case there (the pixels are compiled in: on Windows the filter decodes nothing, the generator does at development time, and the filter converts the compiled-in rectangle itself).]
2. **On demand.** The first reader starts the host without a window; the
   start request carries nothing. The host learns how it was started (the
   launch event on macOS; an argument from the filter or agent elsewhere).
   Started this way it opens the camera only while the reader count of
   ADR-0011 is above zero and quits 30 s after it returned to zero, timers
   stopped meanwhile; a reader arriving in that time cancels the quit, and
   one arriving during exit starts it again. Started by the user, or once
   its window was opened, it stays. One instance runs per user. The "start
   at login" row of ui-spec 7 becomes "keep Garim in the tray", default off.
   - Windows (DirectShow): the filter starts the host as a detached
     process (akvirtualcamera starts its service this way). [pending:
     #619] [2026-12-09 (#619): the shipped filter does not start the
     host today: the call that may start it is absent until the
     conditions of ADR-0019's note are complete (ADR-0021).] B2 measures
     job objects, elevated and sandboxed readers and antivirus first.
   - macOS, first shape: the extension posts a system-wide notification
     when its reader count leaves zero and a per-user launch agent
     registered for it starts the host; nothing is resident. Second shape:
     a small per-user agent listens for the reader-count property and
     starts the host with `NSWorkspace` (Apple's engineers advise a
     resident agent that launches the application). B1's first task is the
     spike: the first shape passes if a post from the sandboxed extension
     starts the agent on a stock Mac; several logged-in users are its open
     question.
   - Whichever shape is built, a reader start must never reach a host
     that already runs as a LaunchServices open: that arrives as a
     reopen, and a reopen shows the window (ADR-0010). The first shape's
     agent runs the host's binary directly (a second process that finds
     the lock held exits with no window and sends the running host
     nothing). The second shape's agent may use `NSWorkspace` only when
     no host runs; the race that leaves (an open delivered to a host
     that is just starting or exiting) is for B1's spike to close
     (added 2026-12-04, with the reopen handler).
     [2026-12-09: with the orderly quit (#608, f9406d5) the window
     for an open delivered to a host that is exiting is as long as the
     stop (0.1 to 0.3 s measured on the development Mac, at most 3 s): a
     reopen that reaches the quitting process is ignored; a known limit
     of 0.1.0. (Entered by the coordinator on 2026-12-09; wording to be
     reviewed by the maintainer.)]
   - Any local process can post that notification or start the host:
     accepted, since such a start opens no camera and ends after 30 s.
     A local process that asks LaunchServices to open Garim while it
     runs with its window hidden makes it show that window on the main
     screen, which starts the preview's camera: also accepted: such a
     process can already start a Garim that is not running, which shows
     the same window (added 2026-12-04).
     Accepting this ADR names the notification centre in ADR-0010's
     operating-system row.
3. **Release at once.** The host closes the physical camera when the
   reader count is zero and its preview is closed: Garim's own rule (the
   camera light going off is the user's proof), where WirePlumber waits 5 s
   and NVIDIA Broadcast 30 s. Phase 3 measures browser renegotiation.
4. **Normal-camera monitor.** It runs only while the host runs, watches
   every video device but Garim Camera, and treats an unreadable state as
   "unknown" (no notice). A camera the host holds is "in use by Garim".
   macOS reads again after the host releases its camera. So ui-spec 6's
   notice that a meeting is using the normal camera no longer appears by
   default (nothing of Garim runs then), only with the tray setting on.
5. **Wake.** On sleep the host stops capture and inference; on wake it
   sends the neutral frame until the first frame processed after wake;
   each transport drops frames queued across sleep (ADR-0011).
6. **Registration.** What starts the host, and the tray setting's login
   item, are registered only once the driver is installed, and removed
   with it (ui-spec 10.8; lanes A4, B1 to B3).

### Consequences

- Good, because nothing of Garim runs between calls (macOS: first shape)
  and an application never finds the camera missing.
- Bad, because each call starts with the neutral frame while the host
  starts (on Windows a run that waits for a resting host's proof first
  delivers no frame for up to the freshness limit plus one tick,
  ADR-0021), the normal-camera notice is lost in its main case, and security
  software may distrust a driver that starts a program (Windows).
- License consequence: none; no code or dependency is taken here.

### Confirmation

Lane tests: `the_host_quits_after_the_last_reader_unless_user_started`,
`a_reader_arriving_before_quit_cancels_it`,
`a_spurious_trigger_does_not_open_the_camera`,
`the_camera_is_closed_when_the_last_reader_leaves`,
`wake_sends_neutral_until_the_first_new_frame`,
`an_unreadable_camera_state_is_unknown`; B1's spike; phase 3's
measurements. The accepting change also edits ADR-0010, ui-spec 6, 7, 9
and 10 and the drivers' host-absence rules.

## Pros and Cons of the Options

- **(a)** Camo started its application when its camera was opened (2020).
  The 30 s is systemd's idle exit; NVIDIA Broadcast sleeps after 30 s but
  stays. No camera program found quits by itself: the quit is Garim's own.
- **(b) Resident.** NVIDIA Broadcast; Microsoft's Media Foundation sample.
  Bad: a process from login for a tool used in calls. Kept as a setting.
- **(c) By hand.** OBS. Bad: the user meets "not running" inside a call.

## More Information

Precedents with repository, commit and lines where recorded:
`research_notes/가림 캠 필터 공개코드 조사/virtual_camera_lifecycle.md`
and `camera_in_use_auto_activation.md`. Relates to ADR-0004, 0008, 0011.

## Amendment, 2026-12-02: how fast "the preview is closed" is known

Rule 3 closes the camera when the reader count is zero and the preview
is closed. The window knows at once that it is not shown where the
toolkit reports it: minimised on Windows and X11, covered or minimised
on macOS and X11. Where nothing reports it (Wayland; a window that
stopped being painted for a reason no field names) the window's demand
for the camera lapses when no full pass of its user interface has
renewed it for one second, so the camera is released up to about 1.1 s
after the last pass. This is how long it takes to notice, not a
waiting time added on purpose: nothing delays the release once it is
known. eframe 0.37 stops running an application's `ui` for a window
that is not visible and, on Wayland, 250 ms after the compositor stops
asking for frames (`eframe-0.37.0/src/native/run.rs` L29-36,
`glow_integration.rs` L680-694); winit 0.30 cannot say whether a
Wayland window is minimised
(`winit-0.30.13/src/platform_impl/linux/wayland/window/mod.rs`
L368-371). The second is pinned by the test
`the_camera_stops_when_no_pass_renews_the_lease`, the immediate case by
`not_shown_stops_the_camera_at_once` (`crates/garim-app`).
A window that is fully covered counts as not shown where the system
reports it (macOS, X11): eframe gives one signal for "covered" and
"minimised" on macOS.

## Amendment, 2026-12-02: a running host with no loop knows the reader count

Rules 2 and 3 open and close the camera on the reader count of ADR-0011,
but until now the host read that count only through a feeding transport,
so a host hidden to the tray (no loop, no feed) could not learn that a
reader had arrived. This amendment (accepted by the maintainer on
2026-12-02) says where the count comes from then.
It covers a host that is already running; starting a host that is not
running stays as rule 2 describes.

- **One watch per host process.** `garim-vcam` gains `ReaderWatch`, made
  once at start-up by `system_reader_watch()` and kept until exit. It
  keeps the reader count current with no feed and no stream, opens no
  camera and handles no frame. It is the one source of the count for the
  host's decisions; the feeding transport's own reading is not used for
  them. Precedents: in OBS's camera extension, akvirtualcamera's service
  and v4l2-relayd the count has one source each (driver, broker, kernel
  module); v4l2-relayd is the one whose producer reads it while not
  producing, subscribed with the initial state.
- **macOS first.** The watch reads the extension's reader-count property
  (ADR-0011) and listens for its change, and re-reads every 5 s as
  ADR-0011 says of the feed; it looks Garim Camera up again when the
  device list changes and at each re-read, so a host started before the
  extension is approved, or across an extension update, recovers by
  itself. Measured on a Mac with the extension enabled, with no feed and
  no stream: the count read correctly 600 times of 600 at about 4 µs a
  read, and the system's privacy log showed no camera request. That the
  bundled application raises no permission prompt for it is likely, not
  yet seen (hands-on). Windows and Linux get their watches with their
  host-start tasks (B2, B3); until then `system_reader_watch()` answers
  none there and the host behaves as before.
- **An unknown count never opens the camera.** While Garim Camera is
  absent, not alive, or its count cannot be read, the watch answers
  "unknown", and no loop is started on it (rule 2: "only while the reader
  count ... is above zero").
- **A stated bound.** If the extension stops answering without leaving
  the device list, the last count can stand until the next 5 s re-read.
  Worst case: the camera stays open about 5 s with no reader. Rule 3's
  "at once" holds in every other case.
- **Not decided here** (with the keeper's design, lane A4, as a further
  amendment): how long a running loop is kept when its count turns
  unknown, and when a start that a reader asked for is tried again after
  it failed. Precedent read so far: no comparable project retries on a
  timer; v4l2-relayd tries again at the next count change.

## Correction, 2026-12-02: a running host does not see Garim Camera return

The amendment above says that the watch, by looking Garim Camera up
again, "recovers by itself" when the extension is approved late or
updated. Measured on the maintainer's Mac the same day (twice): that is
wrong for an extension that is switched off and on again, and by report
for one that is updated.

- When the extension is switched off in System Settings, a process that
  is already running sees the device go at once (its device-list
  listener fires; a re-read and AVFoundation's discovery lose it within
  half a second). When it is switched on again, the extension restarts
  and a NEW process lists the camera, but the running process never
  does: no listener event, nothing in a re-read every 250 ms, nothing in
  AVFoundation's discovery, in thirteen minutes. Its system log shows
  Core Media I/O answering "no plugin for" the returning extension: the
  in-process session makes a plug-in only for an extension that is new
  to it.
- It is known: on Apple's developer forums (thread 734259) a developer
  reports the same after an update ("I do not receive the deviceConnect
  notification"; "Photo Booth cannot automatically refresh the device
  list when the camera extension is updated. The app must be
  restarted"), with no answer from Apple; OBS tells its users "You may
  need to restart OBS" (`plugins/mac-virtualcam/src/obs-plugin/data/locale/en-US.ini`
  at 6b65810); one project (hkay-dev/closeup at c1cd744, `docs/notes.md`)
  tried seven ways of refreshing inside the process, found none that
  works, and relaunches itself once when nothing is disturbed. A first
  approval is disputed (some report the device appearing without a
  relaunch).
- So the reader watch and the transport recover across a FIRST approval
  at best [Changed 2026-12-09: see the amendment 'The gate waits for the
  extension']; after the extension was switched off and on, or updated, the
  host has to be started again. The 5 s re-read stays (it costs
  microseconds and covers the cases that do recover). What Garim does
  about it (telling the user to restart Garim, or restarting itself when
  nothing is disturbed) is a design still to be made and brought to the
  maintainer; until then the window's "Garim Camera missing" state
  stands until Garim is restarted.

## Note, 2026-12-02: Windows has its watch

The amendment above says that Windows gets its reader watch with its
host-start task and that `system_reader_watch()` answers none there
until then. Since pull request #193 (ADR-0021, amendment of 2026-12-02)
Windows has one: made once per process, it owns the readers table and
the wake event for the life of the process and is the one source of the
count there too; it answers "unknown" while another program holds those
names, before its first scan and when its last scan is over two seconds
old. Since 2026-12-03 it also answers "unknown" for a record found
while this process's transport is not started and the filter is not
registered, its registration cannot be read, or another holder has the
frames' name (ADR-0021, note of 2026-12-03). Its stated bound is ADR-0021's (about three seconds with no reader
at worst). Linux still has none.

## Amendment, 2026-12-02 (maintainer): on Linux rule 2 needs the user's switch

On Linux a reader can start the host only through the camera helper
(ADR-0022), and the helper runs only while its autostart entry exists.
That entry is a setting of the user's, off until they turn it on
(`privacy-invariants.md`, review item 2: "응"; wording to be reviewed
by the maintainer). So on Linux rule 2's "the first reader starts the
host" holds while that setting is on, and with it off Garim runs only
when the user starts it. The other systems are unchanged.

## Note, 2026-12-02: the Windows filter's start

ADR-0021's amendment "the filter starts the host" is the Windows form of
item 2. [2026-12-09 (#619): the shipped filter does not
start the host today: the call that may start it is absent until the
conditions of ADR-0019's note are complete (ADR-0021). (Entered by the
coordinator; wording to be reviewed by the maintainer.)] It names the readers that start nothing (session 0, below medium
integrity, an AppContainer, another user than the session's, an elevated
or restricted token, registry virtualization) and the one rule under "the
first reader starts the host" that item 2 did not have: a streaming run
the host has served does not start it again, so a quit during a call stays
quit for that run. It also answers, for the filter's side, "when a start
that a reader asked for is tried again after it failed": at the reader's
next run, and in one process not sooner than ten seconds after the last
start.

## Amendment, 2026-12-02: a reader starts the loop of a running host (macOS)

Entered on the maintainer's word of 2026-12-02 to proceed; the wording is
to be reviewed by them. It answers the two points the amendment "a running
host with no loop knows the reader count" left "not decided here", for a
host that is already running with its window not shown (in the menu bar,
minimised, covered, or on Settings or About).

- **It arrives in steps** (entered before the first of them, as an ADR
  goes before the code). First the keeper's rules below, with no source
  answering the reader count yet: nothing then opens a camera for a
  reader on any system, and the keeper's turn is what it was. Then the
  loop's source answers the count. Last, the one call that passes
  `platform::reader_demand`'s answer to the source turns it on for
  macOS. The roadmap says which have landed.
- **A source that does not answer the count.** For a loop's source that
  has never answered the reader count (every source until the last
  step; Windows and Linux after it), nothing below applies and the
  keeper behaves as it did before this amendment, in particular in what
  re-arms a failed start when the window stops and starts counting as
  shown. A source that has answered once is a reader-demand source for
  the life of the process.

- **Where.** On macOS only. The loop's source passes the reader count to
  the keeper only where `platform::reader_demand` says so. On Windows it does not yet [2026-12-24: it does, since #622; the amendment "on Windows a readers record is a hint" below and its bracket of that day]. Of its three entry conditions two are met by
  the watch since 2026-12-03 (pull requests #312 and #318; ADR-0021,
  note of that day), both by answering an UNKNOWN count, not zero (what
  the watch's public doc promises "while Garim Camera is absent" and
  what macOS answers): an unknown count never opens the camera, where a
  known zero would run the no-reader rule and, later, the idle quit.
  First, a record that outlived a filter that was unregistered is not
  counted: while this process's transport has not started, a scan that
  counts a reader reads the registration, and answers unknown when the
  filter is not registered or cannot be read. A change of
  the registration reaches the count from a later scan, about two
  seconds at most after it happened while no transport of this process
  is started (ADR-0021, note of 2026-12-03). Second, a feeder other
  than Garim is known before the camera is opened: the same scan looks
  at whether the frames' name exists and answers unknown while another holds it (from the first
  scan that sees the name, about a second at most after it was taken),
  so a reader of another program's feed does not start a
  hidden Garim's loop, and a loop that reads `NotOwner` is not kept by
  the watch's count. For about a second the count can be above zero with
  the session still `NotOwner`: the other holder let go between two
  start tries, and the next try makes Garim the feeder. The count of a
  host whose transport started is what it was. The third condition is
  open: whether another process of the same user can write a readers
  record is not checked. [Decided 2026-12-09: see the amendment 'on Windows a readers record is a hint'.] Until it is decided the keeper behaves there as
  before. Measured
  in the Windows guest on 2026-12-03: Edge 158 and Chrome 158 load the
  filter in their video-capture utility process, at medium integrity
  with no AppContainer, and are counted; Teams, Zoom and Firefox are
  not measured. Linux
  has no reader watch.
- **A reader's demand.** A known count above zero asks for a loop, with
  the window shown or not. The start is the window's start, and the
  neutral frame goes first. An unknown count never asks for one. A loop
  that only a reader wanted stops on the turn the count reads unknown,
  with no grace (WirePlumber treats a node in error as it treats zero,
  and Garim keeps no camera open for zero, rule 3). The loop starts again
  when the count is known above zero.
- **The bound after the last reader leaves.** The count is read from the
  watch on each of the keeper's turns (every 100 ms). On macOS the watch's
  count is refreshed when the property changes and re-read every 5 s; it
  reads unknown once two looks were missed, so it is never older than
  10 s. The "about 5 s" above holds while the re-reads run on time. With
  looks missed, the camera can stay open with no reader for up to about
  10 s.
- **A loop that feeds nothing.** A loop that a reader keeps behind a
  window that is not shown, and whose session does not reach the driver
  (not started, not feeding, or Garim Camera absent), is released after
  a start allowance of 10 s. The allowance runs from the return of the
  start, so time spent waiting on a permission prompt is not counted,
  or from the first turn that found a loop not feeding after it fed. The
  release is recorded as a failed start, so the standing count does not
  open the camera again. The window shows it as stopped, with 다시 시도.
  "Garim Camera absent" is under the same allowance, not a stop of its
  own: the transport also answers it for a Garim Camera that is listed
  and alive but has no sink, while the watch goes on counting. A device
  that really goes turns the count unknown within one look, and that
  stops the loop plainly.
- **The 10 s is a stand-in.** It is the Windows filter's start-up
  allowance (`kStartAllowanceMs`), which is not measured and covers a
  host's whole start-up. It is an upper bound on what is bounded here,
  and it follows the measured value when rule 1 sets one. Other
  projects that give up on a capture they started use the same figure
  or a longer one: Chromium fails a capture that has not reported
  "started" after `kCaptureStartTimeout = base::Seconds(10)` (on Media
  Foundation "started" is the first sample;
  `third_party/blink/renderer/platform/video_capture/video_capture_impl.h`
  at 0579b287b6ff); OpenCV fails a read, the first included, after 10 s
  on Media Foundation (`reader->Wait(..., 10000, ...)`, `cap_msmf.cpp`)
  and on V4L2 (`OPENCV_VIDEOIO_V4L_SELECT_TIMEOUT`, default 10,
  `cap_v4l.cpp`, both at 3fef633b), and after 30 s for a GStreamer
  pipeline, which may be a network source (`cap_gstreamer.cpp`). They
  disagree with the projects that never give up: Firefox has no start
  deadline, libwebrtc on Linux waits a second at a time for ever, OBS's
  virtual camera and v4l2loopback show a placeholder for as long as
  nothing is sent. Garim gives up because what it holds meanwhile is
  the user's camera, open with nothing going out. Not measured: Garim's
  own time from a loop's start to its first fed frame, which includes
  loading the runtime and the model and the virtual camera's hand-shake
  and which Chromium's deadline does not cover.
- **A new bounded state.** The camera can be open behind a window that is
  not shown with nothing going out, for at most the start allowance per
  start, while a reader's count is above zero. This is not rule 3's case,
  which is about a count of zero.
- **When a reader's failed start is tried again.** It is re-armed by a new
  demand (a count that was known to be zero and is now known above zero;
  unknown turns between them do not count), by the window being shown,
  and by a retry cause that fits the failure (`may_start`). A count that
  stands does not re-arm it, so a count that stays at 1 for an hour makes
  one start. A loop that opened the camera and died is re-armed by the
  user only, as before (their press; hiding the window and showing it
  again also counts, as before), so a reader cannot reopen the camera on every
  edge while such loops keep dying. A release is re-armed as a failed
  start is. A new demand also re-arms a failed start while the window is
  shown: a meeting application that starts reading is a reason to try
  again with nobody pressing.
- **Pacing.** When the window is not shown, a start for a new demand
  begins at least 10 s after the last such start began. This follows
  ADR-0021's filter ("one process starts the host at most once in ten
  seconds", after launchd's `ThrottleInterval`). systemd's 5 starts per
  10 s, and v4l2-relayd's starting on every event, are not followed. A
  start that an event re-armed (the answer to the permission prompt, a
  camera arriving) is not held by the pacing, and neither is a start for
  the shown window.
- **Count flicker.** A reader whose count goes 1 → 0 → 1 every few seconds
  makes a new demand each time. That re-arms a release, so with a stream
  that never feeds, the camera can be on nearly all the time with nothing
  going out. This is stated, not prevented, and it is a hands-on row: does
  any real application's count flicker so (a device picker that opens and
  closes Garim Camera)? If one does, the change is to pace from the
  release instead of from the start.
- **Another program's feed, on macOS.** The extension gives its sink to
  the newest client. So a hidden Garim that wakes for a reader takes the
  sink from another program that was feeding Garim Camera, as a Garim
  whose window the user opens does already. The readers then get Garim's
  covered picture instead of the other program's. What is new is that
  this happens without the user's act; no such program is known. In the
  other direction, a feeder that arrives after Garim takes the sink.
  Garim's loop then reads `NotOwner` and keeps its camera open for as
  long as the shared count is above zero, with no bound, as a running
  loop does already. Garim never takes the sink back. Both cases wait
  for ownership to be a known fact on macOS.
- **For the maintainer, not decided here; guarded meanwhile.** A reader's
  start before Garim has camera permission would raise the system's
  prompt with no Garim window on screen (first use from the menu bar).
  Should Garim allow that? Until they answer it cannot happen: the
  loop's source answers a reader's count as unknown until camera access
  is granted, and an unknown count starts nothing. The status is read
  without asking, once at each reader's arrival, never on a timer; a
  grant given afterwards (the answer to the window's own prompt) passes
  the count at once. Apple's header says the alert appears by itself
  when a capture input is created while the status is undetermined, and
  its guidance is to request "when the user invokes your app's
  camera-related features"; WebKit starts an already-granted request
  only for a visible page (`UserMediaPermissionRequestManagerProxy.cpp`
  L831-835 at da9ecada) and OBS asks only from its own dialog; Chromium
  and Firefox gate on the browser's own grant with no visibility check.
  Chromium caches the status and re-reads it on events because the read
  "can be expensive" (826520e1, 000c29f6, 4adabaf0); nobody polls it.
  Not covered, stated: the permission reset while a reader's count
  stands (a developer's reset of a running Garim), after which a start
  for that count may still raise the prompt; and access turned on in
  System Settings while a reader stands is seen at the next arrival
  (macOS asks for Garim to be quit then anyway: one Mac, 2026-12-03).
  An answer of "allow" removes the guard in one line.
- **The tray's icon as the second guard (#307), and its limits.** The
  keeper starts a loop for a reader only while the app has said its
  tray icon is present; the app says so after it has shown or
  refreshed the tray. How soon the icon says what is being sent is
  bounded by the app's tray poll (0.5 s) while the app's timer runs;
  whether macOS delays that timer for a hidden app is not measured. A
  reader-started loop whose tray presence is lost afterwards goes on
  (it cannot happen on macOS today: presence is constant once the tray
  is built). On Windows presence is unknown until the tray's icon can
  be known, so no loop starts for a reader there.
- **Decided by the maintainer on 2026-12-03** ("설정한대로 나가도록 해"):
  under the setting "show as is", a reader's loop sends what the setting
  says, a bare face included when the face is not found, without the
  user having opened Garim's window in that run; the menu-bar icon with
  its warning is the surface that says so. It follows that a reader
  starts a loop only while that surface exists: the keeper starts none
  for a reader unless the tray is present. What a Garim with no tray
  and no visible window should do is still theirs to decide: a loop
  started with the window shown and then kept by a reader after the
  window is minimised goes on with no surface, as it has since a reader
  keeps the loop; and an icon that was built but cannot be seen (the
  notch, a menu-bar manager) is not known to Garim.
  [2026-12-09: on Windows the tray's presence can be lost while a
  reader keeps the loop (Explorer gone; a refused probe), and a new
  icon sits in the notification area's overflow by default. The
  maintainer decided on 2026-12-09 ("네 생각대로 해") that on Windows a
  loop sends no bare face under "show as is" while the window is not
  shown or the tray's presence is lost; it sends what the default
  setting would. macOS is unchanged. See the amendment "on Windows a
  readers record is a hint" below.]
  [2026-12-24: the clause on the tray's presence is built (#952). The
  keeper decides by one more input: whether the tray's icon is known
  to be in the notification area, which the window tells it once per
  pass from a check made at most every 250 ms. Not known (no icon, a
  show the system refused, a newest check refused, and from Garim's
  start until the window has first said the icon is there) replaces
  "show as is" and covering off as a window that is not shown does. An
  icon in the overflow counts as there. While the system's shell does
  not answer, the check blocks the interface thread, and the loss is
  seen when it returns or at the stall bound (a limit the maintainer
  accepted on 2026-12-24: "응 받아들임"; `privacy-invariants.md`).
  Measured in the guest on 2026-12-24 for #618 (x64 under emulation):
  no refused check with Explorer alive over 30.8 idle minutes, a file
  copy of about 7 minutes, four scale changes and 5 minutes after
  log-on; after Explorer was killed the icon read unknown 0.13 s later
  and present again 6.3 s later; from a first start to present 10.7 s
  cold, 0.4 s warm, 1.3 s after a reboot, the default holding until
  then. Until #618 is in, presence on Windows is never known, so the
  two settings are never in force there.]
  [2026-12-24, later: #618 is in. The Windows tray reports presence:
  present while the newest show took (icon and tooltip) and the newest
  probe (the stored tooltip set again, one `NIM_MODIFY` per refresh)
  was accepted; unknown otherwise; never absent. "Present" means the
  shell holds the icon, not that it is seen: an overflow icon and one
  the user cannot reach count. A loss is known up to about half a
  second late. With it the gate opens while the icon is there and a
  close hides the window; a reader still starts no loop on Windows
  (reader demand is off there: #622), so "no loop starts for a reader
  there" above stays true for another reason. The tray library does not
  report a failed add: presence is then unknown until the next start.]
- Confirmation: `a_spurious_trigger_does_not_open_the_camera` and
  `the_camera_is_closed_when_the_last_reader_leaves`
  (`crates/garim-app/tests/keeper.rs`), with the keeper's other tests of
  a reader's demand; they arrive with the first step.

## Amendment, 2026-12-03: on Windows a stalled interface thread is not a hidden window

On Windows the system's own loops (a menu held open, a whole-process
stall) can stop the window's passes while the window stays in view;
measured in a guest, the one-second lease then stopped a running loop
and started it again when the passes returned. So on Windows the keeper
tells two silences apart. Passes that go on arriving without a drawn one
for a second mean the interface is alive and the window is not being
drawn: the camera is released as before, up to one pass interval later
(about half a second) where nothing else tells the app. No pass of any
kind means the interface thread is stalled: the window counts as shown
for up to 60 seconds after the last drawn pass, a backstop for a thread
that has hung (the bound is counted from the last DRAWN pass, so nothing
keeps the camera on for longer than it without one); after either
release only a drawn pass shows the window again.

Sixty seconds is a judgement (accepted by the coordinator under the
maintainer's delegation on 2026-12-03, for them to confirm): no source
bounds how long a menu may be held, and every hang threshold found
measures whether a thread takes events, which a thread in a menu does.
What the user can see of it: behind an interface thread that hung, and
a window that was then minimised or hidden, the camera's light stays on
for up to a minute. A stall of the interface thread longer than that
stops the loop; it starts again at the next drawn pass.

macOS and Linux keep the one-second lease: no stall was measured there,
a reader keeps a meeting's loop on macOS, and on Wayland nothing tells
the app that a window was minimised.

Not determined on Windows: a display that is really off; sleep and
wake, and whether the clock counts sleep; a disconnected session; fast
user switching; a monitor unplugged with the window on it. Not fixed: a
visible window that gets only passes without drawing is released as
before when those passes come less than a second apart, and after sixty
seconds when they come further apart (not seen in any row).

Across a system sleep shorter than the bound the loop is kept on Windows
(before this, a sleep of more than about a second ended it, and the loop
that replaced it began with a neutral frame). After the wake nothing
from before the sleep is sent as fresh: a pair captured before it is too
old and the neutral frame goes out in its place; but when the camera
delivers a new frame before any timeout, that frame is processed and
covered as usual with no neutral frame before it, as already happens on
macOS and Linux, where the keeper's clock does not count sleep. No code
observes sleep or wake (this ADR's "on sleep the host stops capture" is
not built); the capture clock counting sleep on Windows is Microsoft's
statement ("Acquiring high-resolution time stamps"), not measured here.

Today's facts on Windows, unchanged by this: the loop keeps running
behind a locked screen (measured, one run, in which a whole-process
stall also released and restarted it once) and, by inference, behind a
covering window and on another virtual desktop. The maintainer decided
on 2026-12-03 that a locked screen is to release the camera unless an
application is reading Garim Camera; that is a task of its own and not
built by this amendment.

## Note, 2026-12-04: what macOS does today, measured

Measured on the maintainer's Mac on 2026-12-04 (one run, a build whose
loop opens no camera, one log line a second): a locked screen, Garim's
window covered completely by another window, and Cmd-H each stopped the
drawn passes at once (passes went on arriving without a drawn one), the
keeper went idle within a second, and a new start followed when the
window was drawn again. So on macOS a loop only the window keeps is
already released behind a lock, through the window not being drawn
(the keeper's side is pinned by its tests: a pass that draws nothing
never counts as a shown window, and the lease's lapse stops the camera;
that macOS stops drawing a locked, covered or hidden window is the
system's behaviour and rests on this run). What it does not give: with
no watcher on macOS nothing tells the keeper "locked", so a reader that
arrives behind a locked screen starts the camera there; if the
maintainer decides that it must not (the question of the amendment
below), macOS needs a lock watcher after all, and with it the question
of the undocumented lock notices. The menu-bar menu
held open for about twenty seconds did not stall the passes, which is
why the stall bound stays a Windows matter. Not shown by this run: a
real camera's light; a reader during the lock.

## Amendment, 2026-12-03: a locked screen ends the window's demand

Decided by the maintainer on 2026-12-03: when the screen locks, Garim
releases the camera, unless an application is reading Garim Camera (a
meeting left running goes on). Only a lock counts; a covered window,
another virtual desktop, a switched-out or a disconnected session are
not a lock (the last two accepted by the coordinator under the
delegation, to be confirmed). Changed on 2026-12-04 for Windows, by the
coordinator under the maintainer's word of that day and told to them:
the Windows watcher takes the session's lock flags as they read, so a
disconnected session counts as locked (nobody is at it) and a session
reconnected over Remote Desktop as unlocked.

The keeper's rule (pull request #354; inert until a platform watcher
tells it "locked": the Windows watcher described at the end of this
amendment does; on macOS nothing does yet):

- When the screen locks, the window's demand ends: a loop only the
  window keeps is stopped within a turn of the keeper; a loop an
  application reading Garim Camera keeps goes on. A loop a reader was
  keeping until less than the reader patience's bound before the lock
  (rule 3's amendment of 2026-12-04) runs on behind the lock for the
  rest of that bound, as it does behind a hidden window: a reader that
  reconnects just before or during a lock keeps its loop (decided by
  the coordinator on 2026-12-04 under the maintainer's word). Passes drawn behind a
  lock (measured on Windows: they go on arriving) do not show the
  window, and a "not shown" reported behind a lock ends no demand on a
  source that answers the count, so passes drawn there do not restart
  a loop that died behind the lock.
- No start is begun while locked, for the window or for a reader (the
  second is a question for the maintainer, built for "no", to be
  confirmed: a meeting that begins to read behind a lock sees the
  not-running picture until the unlock (where reader starts exist;
  elsewhere until Garim's window is shown, as today); Chromium does not start a
  camera while locked). A start already running finishes, and its loop
  is kept only if a reader keeps it (except a window's start that is
  given up, with no reader counted, as ADR-0032's amendment of
  2026-12-31 says). A count that still stands at the
  unlock starts the loop then, where reader starts exist.
- After the unlock the window counts again from the next drawn pass it
  reports after the unlock. Chromium resumes its capture at the unlock
  event; Garim waits for the proof that the window is on screen, so a
  missed or early notice turns no camera on for a window nobody sees,
  at the cost of the time to the next drawn pass (the app asks for one
  at least every half second; not measured after a real unlock). No
  second precedent was searched for.
- A loop that died by itself while the window was not shown is not
  tried again at the unlock, as when a window that was shown opens
  again after its demand ended; on a source that does not answer the
  count, a window that goes on reporting "not shown" re-arms it as
  before. A loop that died while the window was shown is restarted
  after lock, unlock and a drawn pass, as hiding and showing restarts
  it.
- The lock state is the platform watcher's word. A watcher that cannot
  tell for three looks in a row reports "not locked"; fewer keep what
  was last reported (one silent look would light the camera behind a
  lock for a second, since the window goes on being drawn there). A
  lock never cleared cannot stand on Windows: the state is read again
  every second, and three silent looks or the watch's end clear it.

The Windows watcher (decided 2026-12-04; built by pull request #367): a thread of its own asks the
session service once a second whether the session is locked
(`WTSQuerySessionInformationW`, class `WTSSessionInfoEx`; one
`windows-sys` feature, `Win32_System_RemoteDesktop`; the `unsafe`
exception in `rust.md`) and tells the keeper when the answer changes.
There is no query before the first look and no wait at start, and Quit
does not wait for the thread. As built: the reply is freed only after
a call that succeeded (Microsoft documents the free for the returned
buffer and says nothing of a failed call's pointer). After a panic of a
look or of a report the watch ends for the life of the process and
reports "not locked" once; two cases can still leave a lock standing:
a look that never returns while a lock is reported, and a last report
that panics too.

This departs from every project read: Chromium, Electron, Firefox,
KeePassXC and .NET's SystemEvents all take the session notices, and
none polls (Chromium queries once at start and calls the query
expensive). Garim polls because its keeper needs a state, not an
event: a state read again every second cannot get stuck, where a
missed unlock notice would leave the preview without a loop until a
restart, and the poll needs two `unsafe` calls where the notices need
about ten, a window class and a message loop. Measured on one Windows
11 ARM64 guest (build 26300.9974): a call costs 113 µs on average
(worst 4.6 ms; 92 ms and 233 ms once each at a session transition, on
a thread that does nothing else); about 4,100 calls, never unknown and
never a failure; eight lock-and-return rounds side by side with the
notices: no notice missing, the query never wrong where a notice was
right, locked by the time the lock notice came (72 to 235 ms) and
unlocked 74 to 430 ms before the unlock notice.

Its limits: a lock is seen up to a second later than a notice would
show it, plus a turn of the keeper. The UAC secure desktop and a
running screen saver are not a lock by this signal (with "on resume,
display log-on screen" the session locks when the saver ends). For
about 9 s after an automatic log-on the flags read unlocked while the
log-on screen was still up. A Garim started behind a lock with its
window shown may open its camera until the first look that answers
lands. Not
measured: an unlock typed by a user (every unlock in the run was a
reconnect to the console), sleep and wake, fast user switching, a
Remote Desktop connection to the same session, real hardware, a second
build.

Not built on macOS: its watcher (the two distributed lock notices as
Chromium, Electron and Firefox take them, registered for immediate
delivery, plus a query of the session's state at start, which is
Garim's own addition; the hands-on row for the notices is open). This
ADR's "on sleep the host stops capture" is still not built either.

[2026-12-21 (#874, b275c5dd): on Windows "not shown" also gates the
loop's settings. While Garim's window does not count as shown by the
keeper's rules above (minimised; the session locked; no preview drawn:
a screen other than the main one or the picker, a set-up step, or while
Garim is being launched; no drawn pass within the lease, or within the
stall bound while the interface thread makes no pass), a loop that runs
(a program reading Garim Camera keeps it) is given the strong blur in
place of "show as is" and covering on in place of covering off (비활성);
the user's settings return with the first drawn pass that counts. Where
such a switch is on, a drawn pass the toolkit reports as not visible
does not count as shown. A window covered by other windows, on another
virtual desktop or on a display that is off counts as shown, as above.
A running loop is given the replaced settings in the call that reports
the window not shown or the session locked; a loop that is still being
started, when its start returns (until then it sends under the settings
it was started with); a lapse of the lease or of the stall bound is
seen at the keeper's next turn, which can be up to about 20 seconds
later while Garim is listing cameras. Pairs planned before are not sent
after, except one that had passed the output's last check (one frame);
a loop that is being stopped may complete one send; while pairs are
skipped the reader keeps the last frame it was sent, which may be a
bare one, until the next frame or the neutral frame at the output limit
(ADR-0004's bracket of 2026-12-21). A lock the watch cannot read, or a
watch that could not be made or has ended, is not seen (the lock
amendment above), and a pass drawn behind such an unseen lock opens the
gate. Measured in the Windows guest (emulated x64 release host, nothing
painted, no camera): a minimise to "not shown" 40 to 746 ms, no drawn
pass while minimised, shown again 21 to 276 ms after a restore; a lock
to "locked" 745 ms (one repetition), no drawn pass in 89 s locked. Not
measured: the unlock, the first seconds after an automatic log-on, a
painted ARM64 window behind the lock. macOS and Linux: unchanged; a
loop holds the user's settings. Approved by the maintainer on
2026-12-21: "3. 한계승인, 둘 다 추천대로" (the limits; covering off under
the same gate) and "2. 오케이" (limits G, J and K). (Entered by the
coordinator; wording to be reviewed by the maintainer.)]

## Amendment, 2026-12-04 (maintainer): rule 3 waits for a reader that may be reconnecting

Decided by the maintainer on 2026-12-04 ("전부 추천 혹은 알아서", answering the question put with its options; option D). Built by pull request #365.

Rule 3 is amended (2026-12-04). With Garim's window not shown, a loop a
reader was keeping is no longer released on the first turn without a
known reader. It is released when the count has read a known zero and no
reader was known for the system's bound (macOS: 0.5 s; Windows: 2 s), or
has read unknown and no reader was known for 6 s (macOS and Windows). On
Linux both bounds are zero: rule 3 as it was (Linux is paused; nothing
was measured or decided for it).

Why. A reader that reconnects reads as a known zero for a moment, and a
watch that fails one read answers unknown; one such turn took a
meeting's picture: for good on Windows, where nothing starts the loop
again until the window is shown, and for up to the 10 s spacing of
reader starts on macOS. Seen: Chrome on macOS, one scripted run: a zero
of 80 to 86 ms on an immediate stop and reopen (about 525 ms when the
page itself pauses 500 ms, which the macOS bound does not cover); Photo
Booth and QuickTime Player on macOS changed the count only at a step the
user took (no short zero); on a Windows guest a count was known again
150 to 214 ms after a consumer's next start, and two streaming hours
showed no read other than a known count. Why two numbers for a known
zero: macOS's count is pushed by a listener within milliseconds, so a
short bound covers what was seen; Windows's is read by a scan about once
a second, so the bound must span a scan with margin. Why a longer bound
for unknown: it must exceed one look of the macOS reader watch (5 s)
plus a turn.

Given up. The camera is no longer closed at the instant the last reader
leaves. With the window not shown its close begins 0.5 to 0.6 s after
the count reads zero on macOS and 2.0 to 2.1 s after on Windows (the
bound plus up to one turn of the keeper), and up to 6.1 s after the last
known reader while the count is unknown; with a stale count before it,
about 16 s at worst on macOS. On the Windows guest the count itself read
zero 0.4 s after a consumer's own exit and 1.6 s after a kill. How long
the system's light takes after the close is not measured. A loop that
has just lost the frames' name to another feeder keeps a known count for
about a second and then reads unknown: it runs about 1 s plus 6 s while
the driver shows the other feeder's frames. A stalled (not feeding) loop
that lives through a short zero is released as not fed on the turn the
count is known again, and that reader then gets no further start until
something re-arms it (before: the zero turn stopped it plainly and the
reader's return started a fresh loop).

What does not change. The wait never starts a camera; it is not given to
a loop no reader was known for (a loop the window started stops on the
turn the window's demand ends, as before); it ends at once at Quit; with
the window shown nothing changes. A loop only the wait keeps gets no
reopen and consumes no retry.

What the user sees meanwhile (design B). While a loop is kept only by
the wait, the row and the tray say what is being sent, as they did while
the reader was there; they do not say "resting" with the camera open.
Precedent for an indicator that lags off and never reads "off" while
what it watches still runs: GNOME Shell holds "in use" 500 ms after the
camera node stops; Firefox keeps "in use" until the hardware is really
off (3 s by default after a track is turned off); Chromium's indicator
hides at once but with the capture itself ended. Not documented: the
macOS dot and the Windows indicator.

Considered. Releasing at once on a known zero, as Chromium's capture
manager, Apple's extension template, OBS's drivers and v4l2-relayd do
(each is fed an exact count by events; Garim's zero can be the reader
reconnecting). One bound for both (a real departure reads as a known
zero and would pay the unknown's longer bound every time). One number
for a known zero on every system: 2 s (the limit below restated
everywhere), 1 s (covers a Windows scan only just), 0.5 s (does not
cover a Windows reconnect of about a scan). WirePlumber's 5 s for an
idle or errored node (the line this ADR cited for "no grace" is reread:
it waits).

As built (pull request #365), three limits. The stamp the bound runs
from is the time of a keeper turn, not of the reading, so on macOS
(0.5 s is five turns) a short zero seen right after a slow turn can
already be past the bound. For a loop started for a reader the bound
runs from that start's return. On Windows the keeper reads the loop's
signals twice in a turn, and a reader counted between the two reads
keeps the loop, bounded by the unknown's bound.

Not measured. A native meeting application that stops and reopens the
same camera by itself (starting a recording, an effect); FaceTime in a
call; Zoom and Teams; standby and wake; real Windows hardware.

## Amendment, 2026-12-08: when the host asks for the camera extension

Entered by the coordinator on 2026-12-08 while the macOS lane's design
red team is still open; a later change of substance amends this again.
The wording is to be reviewed by the maintainer.

- **The read at launch.** A host started with a window from an
  installed bundle in `/Applications` reads the camera extension's state
  at launch; a host started from anywhere else submits nothing to the
  system. The read raises no prompt and is bounded at 5 s.
- **Who submits the activation request.** The host submits it without a
  click only when a switched-on copy of the extension exists and the
  host runs from `/Applications`: that is the update path, as OBS,
  ptpwebcam and Apple's guide do. Otherwise the request is submitted by
  the user's button, as VCam and ldenoue do. A start without a window
  never submits it.
- **No device call before the answer.** [Changed 2026-12-09: see the
  amendment 'The gate waits for the extension'] Until the read and the request
  have answered (bounded at 5 s for the read and 5 s for the request's first answer;
  a request with no answer at its cap is no longer waited for by the
  launch step or the guide, but its delegate is kept, and it counts as
  outstanding, until its last answer (2026-12-17);
  a request that has answered "needs the user's approval" stays alive
  until its last answer, however long the user takes;
  the answers measured on macOS 26.6.2 came within 0.14 s), the loop's
  source makes no Core Media I/O or AVFoundation device call, so the
  process's first look at the devices meets the device the request left
  in place. DuckDuckGo and Mozilla VPN also wait for the request's
  answer before they use their extension. Measured on 2026-12-08: a
  process that had listed devices before its request did not see the
  replaced camera within 10 s; one that had not, saw it after 2 to 3 s.
  No new approval prompt appeared on a replacement.
  One call is exempt: reading the camera-access status (it lists and
  opens nothing; measured on macOS 26.6.2 on 2026-12-08, a process that
  read the status before its request saw the replaced camera as one
  that had not). Asking for camera access is not exempt and waits for
  the answer.
- **Replacing an installed copy.** The replacement callback answers
  "replace" when the version strings differ and "cancel" when they are
  equal, so two builds of one version do not replace each other; a fix
  needs a new version. [Changed 2026-12-16: see the amendment
  'equal versions keep the installed copy'. With System Extension
  developer mode off the system does not ask when they are equal, so
  "cancel" is answered only with that mode on; and the version meant
  is the extension's own.]
- **Record.** The measurement's record is the macOS lane's hands-on note
  of 2026-12-08.

## Amendment, 2026-12-09: the gate waits for the extension

- **What was found.** The maintainer installed the rehearsal build 0.0.1
  on a second Mac (an M3 Max) and allowed the extension in System
  Settings. The window stayed on its unchanging checking frame
  ("Garim Camera를 확인하고 있어요") for at least 10 s by their account
  (the driver's settle: 15 s plus up to 5 s) and then asked for Garim
  to be reopened ("가림을 다시 시작해 주세요"); reopened, it worked.
  By the code and this ADR's measurements (note of 2026-12-02, amendment
  of 2026-12-08): on a first install the launch step ends at once (no
  switched-on copy exists), the gate opens, the reader watch lists
  devices, and a process that has touched Core Media I/O before the
  extension exists for it does not gain the camera: measured for an
  extension switched off and on and for a replacement; for a first
  approval it is inferred, and matches the one install seen. So a first
  install is expected to reach "reopen".
- **The gate's rule.** The real source (reader watch, camera list,
  capture, virtual camera, and the remembered camera-access request) is
  made only when the driver's `may_open` is true. "In place": a
  switched-on copy of the extension is known, by a read or by this run's
  own request completing (which counts even if later reads fail; a read
  that answers with no switched-on copy ends it, except in the
  confirmation after a completion, which ends at the first read showing
  the copy on or at the settle's length). On an ordinary launch this
  confirmation means three more properties reads after the request
  completes (at 1 s, at 2 s and at the settle's end). `may_open`: the launch step has ended and the
  extension is in place, or the driver cannot say: not an installed
  bundle; the launch step's limit passed without the step's own end, or
  one driver step has run longer than it; a caught panic, once the
  launch step has ended (during the launch step a panicking driver is
  treated as a stuck one and the step's limit opens the gate);
  three failed reads 5 s apart (`Failed(StateUnreadable)` while they
  stand). Latched: the gate never closes (`StateUnreadable` itself
  stands only while the failures do). An exit by the clock wakes nobody:
  the keeper sees it at its next `readers()`, every 100 ms.
- **What the driver publishes.** One snapshot, read by one atomic load:
  the state, "listed", "in place", `may_open`, `replacing`,
  `listed_stays` (added on 2026-12-17; its meaning is the item after
  this one), `requests_at_rest` (added the same day; the item after
  that, which also says where its reading takes a second load), and
  `refresh_served` and `last_read` (added on 2026-12-18; the item after
  that one; with them a reading takes three loads). A new
  state, `Finding`:
  the extension came into place in this process after its launch step
  ended and before the process looked at the devices; it leaves for
  `Approved` when the camera is listed, for `ApprovedNotVisible` when the
  settle passes, and for the read's own state if the copy is switched off
  again; never on an ordinary launch, after an update, or after a look
  (off and on under an open gate ends in `ApprovedNotVisible`). New kind
  `SetupFailure::StateUnreadable`: the system did not answer about the
  extension's state three times running; a read that answers ends it.
- **`listed_stays` (added 2026-12-17).** Garim Camera is listed to this
  process, and the copy the system runs is the one this bundle carries, with
  nothing of this run still able to replace it. True when the launch step has
  ended and every activation request of this run has had its last answer (one
  given up at its cap included); the last read that answered was submitted
  after that and shows a switched-on copy, not being uninstalled, with both of
  the bundled extension's version strings (read once at start from the
  extension's `Info.plist` inside the bundle), no switched-on copy of other or
  unknown versions, even one being uninstalled, and no copy of other or
  unknown versions awaiting approval; since the first of the reads in a row
  that showed this, the reader watch listed the camera at two looks in a row
  (looks run one at a time, so the second began after that read had answered);
  no look of this process listed the camera while the last read showed a
  switched-on copy of other or unknown versions; no request of this run
  answered "after a restart of the Mac"; and the bundled versions could be
  read. A failed read, or a read that shows the same again, leaves it as it
  was (so it can stay true after the system reports a change of the extension
  if every read after that fails: a caller that needs "true and the state
  readable" looks at both); a caught panic in the driver makes it false for
  the rest of the process. A copy of other versions awaiting approval keeps it
  false because its approval would replace the listed device without any
  request of this run; a Mac with such a waiting copy therefore holds to the
  app's bound at every unattended start until that copy is approved or removed
  (whether such copies exist on real Macs is not measured). Stated limits: a
  read that lags and still shows the old version when the new device is listed
  makes that run hold to the bound; what the system does to a capped request
  when the button submits a new one is not measured (the fact is false while
  either is outstanding); the condition about a look that listed the camera
  beside a switched-on copy of other versions sees only a read that has
  answered: a look that lists the old device while no read has answered (the
  launch read pending or failed) is not recorded; the fact still does not turn
  true in such a run by the measured order (a process that saw the old device
  never lists the replaced one, ADR-0029 R4, four of four), but that condition
  is not what prevents it there. Always false where there is no camera
  extension. Also always false in a Garim that does not run from an installed
  bundle: the bundled versions are taken only from the bundle the
  installed-bundle check accepted, so a development run outside
  `/Applications` that reaches `Approved` through an installed extension has
  it false. An update start happens only from an installed bundle, so R5's
  hold does not meet this. Precedents, read at the commits named: Windscribe
  Desktop (`aef38065`, `systemextensions_mac.mm`: the bundled
  `CFBundleVersion` read from its own bundle and compared with the enabled
  entry's; no trust in an answer taken while an activation is in flight; a
  re-query after every terminal callback); DuckDuckGo (`26a6860f`,
  `SystemExtensionManager.swift`: "already active" only for an enabled copy,
  not awaiting and not uninstalling, of equal versions; a failed properties
  request is unknown); sing-box for Apple (`142bbdc7`,
  `SystemExtension.swift`: both version strings compared). Where Garim
  differs: DuckDuckGo treats a waiting entry beside an enabled one as stale
  because it decides whether to submit an activation; Garim asks whether the
  listed device can be replaced without a request of this run, and the user's
  approval of a waiting copy does exactly that. Windscribe puts no time-out on
  an activation; Garim keeps its cap for the launch step and the guide, but
  the cap no longer ends the request. The two looks rest on an ordering
  argument from the code; no precedent was searched for them.
- **`requests_at_rest` (added 2026-12-17, for the install of ADR-0029,
  which must not seal while a request of this run may still act).** No
  activation request of this run is outstanding, and the driver will
  submit none by itself. On macOS, true exactly when all of these hold:
  the launch step has ended (by its own end, not by its limit passing);
  no activation request of this run is alive (one the system answered
  "needs approval" stays alive until it ends, which may be never); none
  that was given up at its 5 s cap is still without its last answer
  (which may never come); every call of `DriverSetupHandle::request` so
  far has been stepped by the driver (so it is `false` from the moment
  such a call returns until the driver has dealt with it, whether or
  not a request is submitted); and the driver has not been broken by a
  panic (then `false` for the rest of the process). It holds for the
  moment it is read: while it is `true`, an activation is submitted
  only if `request` is called, so a caller that acts on it must not
  call `request` in between. It speaks of this process's requests only:
  what the system still holds from an earlier run of Garim (an entry
  awaiting approval, seen only in a read of the extension's state) is
  not in it. A change wakes as any other does, except that its turning
  `false` by a call of `request` wakes nobody before that call is
  stepped. `true` where there is no camera extension, and, in a Garim
  that does not run from an installed bundle, once the launch step has
  ended. Reading it takes two loads, not one: the count of calls of
  `request` not yet stepped, then the published word; the snapshot's
  other fields are still one value read at once. Publishing it means
  more wakes: a step that changes only this bit now wakes (the
  button's request being submitted, a request's last answer, a late
  last answer of a capped request, the launch's end when the state
  stays the same). The decision for the strict fact (a request given
  up at its cap with no last answer leaves the run not at rest) is the
  coordinator's, on the macOS lane's plan: no source says what the
  system does with a request that got no callback before its cap
  (Apple's "remain pending until user approves, or until the
  application exits" speaks of the approval callback only); LuLu gates
  on a prior request's last callback without a bound, DuckDuckGo gives
  up after 120 s and submits again. Its stated cost: such a run, one
  whose request awaits the user's approval, and (by the consumer's own
  composition with `replacing`) one whose replaced copy's device is
  never listed, end every press of 지금 설치 at "ready" until Garim is
  started again. Not measured: what an exit does to a pending request
  (the sources disagree), and how often a real Mac meets these cases:
  rows of the update rehearsal (`docs/release.md`).
- **A read the caller caused, and how it ended (added 2026-12-18, for the
  install of ADR-0029, which reads the extension again before it seals).**
  `DriverSetupHandle::refresh` returns a `RefreshTicket` (it returned
  nothing): it asks for a read of the extension's state and returns the
  call's ticket; if a read is in flight, one more is submitted when it has
  ended (until now such a call was dropped). A caller that acts on the
  answer waits, at most `FRESH_READ_WITHIN` from the call and looking at the
  snapshot at least once, until `refresh_served` is at least its ticket, and
  then reads `last_read` and the facts from that same snapshot; not served
  in that time: the driver is held up or broken, and nothing may be
  concluded. `RefreshTicket` is `Copy` and only compares; it has no
  `Default` and no public constructor, so a ticket comes only from `refresh`
  (it is not `#[must_use]`: callers that only want a read soon ignore it).
  `SetupSnapshot::refresh_served`: every call of `refresh` up to this ticket
  has been served: a read of the extension's state that was submitted after
  the call has ended, however it ended, or there is nothing to read here; a
  snapshot that shows a ticket served carries facts no older than the
  publication of the read that served it; on macOS it stops rising once the
  driver is broken by a panic; where there is no camera extension every
  ticket is served from the start. `SetupSnapshot::last_read` is `LastRead`:
  `NothingRead` (no read has ended: none was submitted, where there is no
  camera extension or Garim does not run from an installed bundle, or the
  first has not ended yet), `Answered` (the snapshot's facts are from that
  answer or a later one) or `Failed` (failed, not submitted or out of its
  bound; also when the bundle could not be checked at start; the facts are
  older than the read). `FRESH_READ_WITHIN` is 11 s on macOS (twice the
  read's bound of 5 s, for a read in flight and the one after it, and one
  second of margin as the launch step's limit has) and zero elsewhere.
  Decided, with what was read: a TICKET, over two published counts (the
  caller must keep a two-step protocol and two numbers are published for
  one), a stamp with a freshness window (a clock in a machine that reads
  none; it answers "recent", not "after my call"), a completion per call
  (the end apart from the snapshot) and one bit "no call is unserved" (it
  starves with two callers): the shape of Kubernetes' `generation` and
  `status.observedGeneration`. A failed read serves its ticket, as
  DuckDuckGo's request resumes its caller with a failure as with a success
  (`SystemExtensionManager.swift` l.326-342, l.361-362 at 517a4c66); a
  caller that ACTS begins nothing on `Failed` (a failure is not evidence;
  the three-failure rule that keeps the last state is a rule for what is
  shown). The outcome has three values because two would stop every install
  where nothing is read. A refresh that meets a read in flight asks one more
  after it, as client-go's work queue marks an item re-added while it is
  processed and queues it again (v0.30.0, `util/workqueue/queue.go`
  l.124-127, l.219-221). The served ticket lives beside the published word,
  stored after it and loaded before it, so a snapshot that shows a ticket
  served never carries older facts. After a panic `refresh_served` stops, so
  the one rule "not served within the bound: begin nothing" covers a broken
  driver; in sleep both clocks stand still (read at the macOS SDK's
  `dispatch/time.h`, whose default clock is based on `mach_absolute_time()`,
  and at std's source, `CLOCK_UPTIME_RAW`; that the binding's "now" is that
  default clock was inferred, not read; the rule holds whichever way the
  clocks run). More wakes, intended: a publication that changes only
  `last_read` or only serves a ticket wakes (a single failed read used to be
  invisible).
- **The fold's rules for an approval.** `Finding` has its own bound in
  the driver, twice the settle (30 s; its ordinary longest is the settle
  path, about 25 s: the first look, the settle, and the confirming read
  waiting up to one look of the watch and its own bound); at the bound
  the state is whatever is then known. Right after a completion the fold
  uses "in place", not the last read, so a lagging read does not publish
  "awaiting approval". A first install's "needs approval" answer (it
  arrived while no switched-on copy was known) is dropped when a read
  shows a copy switched on and no entry of that read still awaits
  approval, and the request stays alive for its
  completion; an update's (it arrived while a copy was on) is not
  dropped. After three failed reads the state is
  `Failed(StateUnreadable)` even when older entries are still held.
- **How a held driver learns of a switch-on** (reads are properties
  requests, not device calls): its own request's answers; on macOS 15.1+
  the system's extension observer, whose callback for Garim's extension
  starts reads at once, at 1 s and at 2 s (where it is missing or fails to
  register: one log line, not an error); the window's `refresh()` every
  5 s while it shows a setup frame with the gate held and is not hidden
  to the tray; and its refresh on regained focus.
- **A held start.** `start` waits for the launch step and only then
  asks `may_open` (asking first would fail the first start of every Mac
  whose extension is already approved and bring it back through the
  retry). It does not wait for "in place"; it returns a
  non-fatal "held" (`Output`, `WaitForDevice`) having made nothing, and
  when a `readers()` or `cameras()` call opens the gate after a start
  was refused, the gate asks the keeper for that start (a later start
  that succeeds by itself asks for nothing). While held,
  `readers()` answers none, nothing on the frame path changes and no
  camera of any kind is opened. Nothing of Garim's is sent while held;
  the extension, if it runs, shows its own "Garim is not running"
  picture.
- **The guide's order.** Garim Camera first, camera access second (the
  access request is made only when the gate opens). Measured 2026-12-09
  (one Mac, macOS 26, an unsandboxed probe, camera access not determined;
  no sandboxed one): the device list held Garim Camera at the first look.
- **What does not change.** An update whose new copy awaits approval
  while the old copy is on and serving: the gate opens as before (the
  coordinator, 2026-12-09), since holding it would take a working camera
  away with the window possibly hidden, and a replacement by the same
  team asked for no approval in every measurement of this ADR. The cover
  policy (ADR-0004). Reader demand, once the gate is open.
- **Considered and not taken.** A background schedule or grace period of
  Garim's own: no precedent, removed after the plan's red team. Holding
  the gate during an update's pending approval (above). Garim relaunching
  itself first (route (b)): kept as the fallback for an extension switched
  or updated under a running host, and for 0.1.0 if a first approval on a
  clean machine shows route (a) failing.
- **Precedents.** No project was found that holds device calls back for a
  first approval (searched: OBS, closeup, mosaico-cam, LemurCam,
  silhouette, ldenoue/cameraextension, about twenty smaller ones); the
  decision rests on Garim's own measurements. OBS
  (`plugins/mac-virtualcam/src/obs-plugin/plugin-main.mm` at d6101e1)
  submits the request when its output is created (L262-264), sets its
  "installed" flag when the request completes (L105-107) and looks the
  device up at its start (L376-417), and tells the user that a restart
  may be needed (`plugins/mac-virtualcam/src/obs-plugin/data/locale/en-US.ini`
  L2-3 at d6101e1); it refuses to start its virtual camera output while approval
  is pending (L117-119, L301 at 552a88a8). Line numbers here refer to
  the commit named with them. hkay-dev/closeup notes that the
  list is built at the process's first lookup (`docs/notes.md:42` at
  c1cd744) and relaunches itself once (`App.swift` L900-925). LemurCam
  re-reads every 2.5 s while its setup window is open, the one re-read
  found while approval is awaited (`SetupView.swift:65-75` at 575040b3).
  Mozilla VPN registers the workspace observer on 15.1+, only warning if
  that fails (`src/platforms/macos/macosextensioncontroller.mm` L41-48 at
  de078a96); DuckDuckGo takes its callbacks as one change and re-reads
  (`SystemExtensionManager.swift` L370-433 at 8ec86549), once after
  300 ms (`macOS/DuckDuckGoVPN/DuckDuckGoVPNAppDelegate.swift:545-549`
  at 8ec86549); Mozilla VPN takes the callback itself as the answer.
  Garim's reads at once, at 1 s and at 2 s are its own steps, without
  precedent: three reads spanning 2 s cover a lag several times
  DuckDuckGo's 300 ms, and a read was answered in 0.06 to 0.3 s in the
  logs of 2026-12-09, so the three do not overlap. Both wait for
  the request's answer (Mozilla VPN L514-529 at 646f3e6; DuckDuckGo
  L478-576 at 3121b78). Three attempts follow sing-box (three tries 1 s
  apart, `SystemExtension.swift:102-119` at 09a1dae5), spaced by the
  read's own 5 s bound; Windscribe retries once
  (`systemextensions_mac.mm:329-335` at 8df28931); DuckDuckGo
  (`SystemExtensionManager.swift:61,63,176-184` at 3121b78e), DefGuard
  (`system_extension.rs:21,225-235` at 2a250dae), plank
  (`camera-activation.m:154-162` at feaebce5) and isocast
  (`virtual_camera.m` L308 at dd2d1038) give up at once; IVPN
  (`addon.m:217-226,263` at 2e579a89) and LemurCam
  (`CameraExtensionController.swift:430-431` at 575040b3) keep the last state (for
  DuckDuckGo, Windscribe, IVPN and DefGuard only the read function was
  read, not its callers).
- **Stated limits.** With Garim's window closed to the tray, a later
  switch-on is noticed only by the system's push (seen for a replacement on macOS 26 on 2026-12-09: the driver logged the system's notice three times within 0.4 s of replacing the extension; not yet seen for a switch-on in System Settings or a first approval) or when the window is shown again;
  until then a reader gets no picture, and a reader's attempt to start
  Garim does not show the window. The window's 5 s `refresh()` runs while the window
  runs passes, which macOS stops for a fully covered window (measured 2026-12-04).
  The limit on a running step sees only the driver's own step. A copy switched off within
  the settle's length after an approval reads as in place for that long.
  A first approval on a clean machine is not yet measured: route (a) is
  to be proved by a first approval on the maintainer's M3 Max with the
  fixed build before 0.1.0 relies on it; until then it rests on the
  replacement and off-and-on measurements.

Entered by the coordinator on 2026-12-09 from the macOS lane's closed
design, under the maintainer's delegation; wording to be reviewed by
them. The product changes it brings (no camera is opened while Garim
Camera is not in place; the guide asks for the extension first) were
reported to the maintainer that day.

## Amendment, 2026-12-09: on Windows a readers record is a hint

- **The question.** The "Where" item above leaves reader demand off on Windows (`platform::reader_demand` answers no there, `crates/garim-app/src/platform/mod.rs:82-95`): "The third condition is open: whether another process of the same user can write a readers record is not checked" (L328-331). Not on screen means, on Windows today, minimised or locked: closing the window quits Garim (`docs/roadmap.md:1980-1984`). Citations are at origin/main 9b90ed2.
- **What a forged record gains, and does not.**
  - Nothing new against the camera: Windows grants desktop applications the camera as a class ("Camera privacy settings for desktop apps can't be changed at an individual desktop app level", Microsoft's support page on app permissions for a camera); a desktop program of the user can open the real camera itself.
  - It can make Garim hold the camera, running or resting; ADR-0021 accepts this residual already (`0021:243-245`, `:507-514`). The system's camera indicator and privacy page should then name Garim: expected, not yet seen on a real PC (`docs/roadmap.md:1924`).
  - What it can read is what any reader of Garim Camera gets: `Frames` grants the user read only (`crates/garim-vcam/src/windows/objects.rs:157-160`) and holds the host's finished `OutputFrame` (`0021:137-141`), the cover policy's output; a bare face only under "show as is", which the tray announces (`docs/ui-spec.md:92`). [Corrected 2026-12-20: a bare face under "show as is" or 비활성, which the tray announces, and by the candidate rule (ADR-0004's amendment of 2026-12-20), which it does not.] Never the raw camera frame.
  - A process of the user can set `Wake` with no record at all (the filter opens it with `EVENT_MODIFY_STATE`, `platform/windows/src/frame_source.h:77`, and sets it at each claim, `frame_source.cpp:325`): that only makes the watch scan early; a scan that finds no counted record asks for nothing.
  - Who can write. The host creates the objects; the filter never creates a named object (it opens them, `frame_source.cpp:32,369,469`; its only creations are two unnamed events of its own thread, `filter.cpp:123-124`, and `CreateProcessW`, `host_start.cpp:417`). `Readers` and `Wake` are made by the reader watch once at start-up, `Frames` by the transport at each start (`0021:447-458`), each with an explicit descriptor (`sys.rs:205-226`, `:257-268`): owner the user, a protected DACL for the user, SYSTEM and OWNER RIGHTS (no `WRITE_DAC` for anyone), and a medium label with no-write-up, `S:(ML;;NW;;;ME)` (`objects.rs:157-179`; `0021:61-81`). Other users cannot open them; a low-integrity or AppContainer process cannot write `Readers` or set `Wake`: measured in the guest with default descriptors (`0021:78-81`, provisional) and in the descriptor's test (`0021:303`); an AppContainer writer against the product's descriptor is not verified (`0021:268-273`).
- **Precedents** (read at source; none verifies the sender).
  - OBS Windows, obsproject/obs-studio at d6101e1a8a38: `shared/obs-shared-memory-queue/shared-memory-queue.c` L85 (created with NULL security), L115 (the filter opens read-only); `virtualcam-filter.cpp` L216-237. No reader-to-OBS signal; nothing starts OBS.
  - OBS macOS, same commit, `plugins/mac-virtualcam/src/obs-plugin/OBSDALMachServer.mm` L71-75: any connecting port becomes a frame recipient; no pid or audit-token check.
  - akvirtualcamera, webcamoid/akvirtualcamera at 9cf77ae6379e: `VCamUtils/src/messageserver.cpp` L134 (listens on `INADDR_ANY`), `Service/src/service.cpp` L238-243, L274 (self-reported pid, unverified). Listening opens no camera.
  - UnityCapture at 3ed54c325e0a, `Source/shared.inl` L54, L88, L119: a "want frame" event with the default DACL, set by the filter, unverified; it throttles a running game and opens no device.
  - Microsoft's VirtualCamera sample, microsoft/Windows-Camera at 626f8b19c5f3: `Samples/VirtualCamera/VirtualCameraSystray/SystrayApplicationContext.cs` L77-81 (a pipe granted to `WorldSid`, ReadWrite), L101-102 (`// Launch main app` on any connection); `AugmentedMediaSource.cpp` L154-156, L269; README L17, L205. There the physical camera is opened by the media source in the Frame Server on a real client's start, not by the app the pipe launches; Garim's host opens the camera itself, so Garim's guard is visibility, not architecture.
  - No sentence of Microsoft's was found that processes of the same user are not a security boundary (the MSRC servicing criteria name user, session and process boundaries and say nothing of same-user processes); the decision does not rest on one.
- **Decided** (option (a), the record as a hint):
  1. A readers record is a hint that a reader may be present, not a grant: it may ask the keeper for a loop, and the loop still starts only through the keeper's existing guards (camera access known to be granted, the tray icon present: `crates/garim-app/src/keeper.rs:609-614`), with the neutral frame first ("A reader's demand", above). [Corrected 2026-12-09: on Windows the guard "camera access known to be granted" holds nothing back: the status always answers granted (the trait's default, `crates/garim-capture/src/capture.rs:86-92`); Windows' own per-user switch refuses the open, the start fails and Garim sends nothing (`crates/garim-app/src/source.rs:944-995`); the reader sees the filter's own frame (`platform/windows/src/frame_reader.cpp:65-103`: for a run not yet served: grey while its start-up allowance of 10 s is counted, `platform/windows/src/frame_source.h:85` [`kStartAllowanceMs`, line 92 since #163's Windows half], then "not running"). 2026-12-28: that code is `placeholder_kind` in the same file since #163's Windows half, and the allowance is counted from the run's latest sign, ADR-0021's amendment of that day; "not running" is now a picture.]
  2. The objects keep the security they have today: created by the host; the filter never creates a named object; owner the user; a protected DACL for the user, SYSTEM and OWNER RIGHTS; a medium label with no-write-up (`objects.rs:157-179`). No code change is needed for this; any change that widens it reopens this decision.
  3. Garim holding the camera for a reader is always visible: in Garim's tray (row 7, solid mask, "얼굴 가리는 중 / Face covered" while an application reads Garim Camera, `docs/ui-spec.md:63,99`; row 1, the Camera glyph, when a bare face is sent, `:92` [Corrected 2026-12-20: bare faces sent by a setting; the candidate rule's, ADR-0004's amendment of 2026-12-20, are not marked.]) and in the system's camera indicator. [Corrected 2026-12-09: on Windows 11 a new icon sits in the notification area's overflow by default, so it is visible only to a user who opens the overflow or has promoted the icon; the Windows lane measured that the shell answers the same for an overflow icon and a promoted one (build 26300). The maintainer was told and decided: on Windows a loop sends no bare face under "show as is" while the window is not shown. Beside ADR-0012's macOS limit on an icon that was built but cannot be seen.] An application reads Garim Camera while the filter's streaming thread beats its record, which it does only while the graph runs (`platform/windows/src/filter.cpp:650,657`): a graph left paused does not count, and one paused after running stops counting by the rule of sentence 5.
  4. A record alone never changes a setting and never starts a process. (The filter, loaded in a real reader, may start the host; that is "camera starts Garim", a separate item.)
  5. A reader that stops normally clears its own record at once by compare-and-swap (`frame_source.cpp:174,244,252,262`, `:490`). The record of a reader that died or hangs stops counting when its heartbeat stands still: the host frees it after a second, judged at a scan; with the late-scan rule about three seconds at worst (`0021:202-216`, `:500-506`); a suspended or hung reader also stops counting and claims again when it resumes; so does a reader whose graph is paused. A process that keeps beating keeps counting: the residual already accepted (`0021:243-245`, `:507-514`).
  6. Option (b), verifying the reader, is not built. Cost: the record carries a random token and a heartbeat, "never derived from a process id" (`crates/garim-vcam/src/windows/layout.rs:348-353`), and ADR-0010 forbids the transport anything that names a reader, "no process id, no path" (`docs/adr/0010-no-ip-networking-local-ipc-allowed.md:53`); verifying would need an ADR-0010 amendment, a new layout version with new names (`0021:59-60`), and opening each reader's process, which an elevated reader would refuse to a medium host (not verified). Gain: little, since a forger of the same user can load Garim's filter DLL into itself and pass a "module loaded" check (reasoning, not measured), and could open the camera directly anyway.

  With these, `platform::reader_demand` may answer yes for Windows; its doc and the "Where" item are updated in the same change.
- **Not decided here.** Camera starts Garim (`HostPath` written by the installer, `--started-by-camera`; roadmap 10, item 5). [2026-12-21: no `HostPath`; the filter's start step, ADR-0021. (Entered by the coordinator; wording to be reviewed by the maintainer.)] A host alive in the tray with no window (roadmap 10, item 3). The measurements with real meeting applications.
- **The invariants.** (1) Cover: not touched; a reader's loop starts with the neutral frame and follows the cover policy; no path to the raw frame is added. (2) No recognition: not touched; the record holds a token and a heartbeat. (3) No network: not touched; the objects are ADR-0010's named forms, unchanged. (4) No persistence: not touched. (5) Licences: not touched; nothing copied, no dependency. None is weakened.
- **Open facts, not verified.** An AppContainer writer against the product's descriptor (`0021:268-273`). The system's camera indicator and privacy page on a real PC (`docs/roadmap.md:1924`). Readers other than Edge 158 and Chrome 158 (L331-335): Teams, Zoom, Firefox. A reader's start with the screen locked. The guest's window has not opened in any boot since 2026-12-09 10:35, so the reader-demand rows may be CI-only (the two runners) for a while.

Approved by the maintainer on 2026-12-09 ("승인", to the six sentences as put to them). Entered by the coordinator; wording to be reviewed by them. Nothing is built by this amendment: `platform::reader_demand` still answers no on Windows until the change that switches it, which also needs the Windows tray to report its presence: a reader's start passes only while the tray icon is present (`keeper.rs:2085-2089`), and the Windows tray reports "unknown" today (`crates/garim-app/src/platform/windows.rs:285-287`), so with `reader_demand` alone a reader would still start nothing. What holds the rules by test: the keeper's and the source's tests on every system, `garim-vcam`'s Windows watch tests on both runners, and the filter's own (a paused source opens nothing; the count returns to zero after pause and after stop). The end-to-end rows (a streaming probe and a minimised real host: its capture opens, and closes within the bounds after the probe stops (a scan, then the keeper's two seconds for a known zero, `crates/garim-app/src/platform/mod.rs:117-131`); a forged record: the host starts and the tray says so) need a machine whose window opens and that has a camera; no CI runner has either, so they are run by hand and recorded, not claimed. A stated limit: on Windows the host does not read the per-user switch that lets desktop applications use the camera before a reader's start; with it off the start ends as a capture error, that is the neutral frame. [Corrected 2026-12-09: Garim sends no frame then; the reader sees the filter's own frame (see the note to sentence 1).]

[2026-12-24: built by #622. `platform::reader_demand` answers yes on Windows; the amendment's condition, the tray's presence, is met by #618. An application that opens Garim Camera while Garim's window is hidden starts a loop when the tray's icon is known to be there, the session is not locked and the reader count is known above zero; the loop is handed the replaced settings while the window is not shown (#874, #952). What the amendment did not say and the code does: (1) a record that keeps beating also holds back an update by Garim, pressed or automatic, for as long as the count is known above zero (the amendment named only the camera and Quit); (2) Quit asks first only while a loop runs or is being started: with no loop (a start that failed) it quits without asking; (3) with demand on, what keeps a running loop on Windows is the reader watch's count, not the loop's own signals, and with the window not shown a loop that feeds nothing within the start allowance (10 seconds) is released; (4) after a loop that ended by itself a reader does not start one again until the user retries or the window has been shown and then hidden again; (5) after a failed start the same count does not try again. Seen on 2026-12-24 in the Windows 11 ARM64 guest, which has no camera (filters registered by the Arm64 Setup, the x64 application unpacked and run under emulation; every start fails there, and an attempt is read from its warning line): one attempt 0.15 s after an x64 reader's arrival and exactly one in 30 s, one more for a second arrival, one for an x86 reader; none in 40 s while Explorer was held down, and one 0.55 s after the icon was there again; none in 30 s at the lock screen (the unlock was not seen: no password is typed); Quit with a reader and no loop quits at once; closing to the tray, or opening Settings, with a reader attached makes one more attempt (the window going from shown to not shown re-arms a start; not traced further). NOT SEEN: a loop that runs for a reader on Windows and what it is sent (no camera in the guest), the native Arm64 application, real call applications, Windows 10, a real PC. Entered by the coordinator; wording to be reviewed by the maintainer.]

Also switched on for Windows by reader demand, existing keeper logic (2026-12-09). A loop that died by itself while the window was hidden is not started again by a reader nor by the window's return; it waits for Retry or another hide-and-show (`crates/garim-app/src/keeper.rs:2152-2156`, `:1602-1609`). A record that keeps beating makes the tray's Quit ask first as well as holding the camera (`quit_cuts_a_reader` in `crates/garim-app/src/view_model/tray.rs`; until pull request #912 of 2026-12-22 the rule was `quit_allowed` and the Quit was refused): the keeper lets go of a reader's loop only when the feed is stalled (`keeper.rs:2580-2583`), and the feed counts for a session that is the owner or not (`keeper.rs:1352`); on Windows the session reads as owner from the host's first frame on, whoever reads (`crates/garim-vcam/src/windows/camera.rs:425-428`), so with a count known above zero the loop is kept for as long as the record beats. A loop that only a reader wants stops once the count has read unknown for 6 s while the window is hidden (so today already; `keeper.rs:232-236`; `crates/garim-app/src/platform/mod.rs:149-153`); new with reader demand: a reader starts one again on a count known above zero (`keeper.rs:1259-1263`), with the window not shown at most once in 10 s (`READER_START_SPACING`, `keeper.rs:302`). (Entered by the coordinator on 2026-12-09 on the maintainer's word of 2026-12-09; wording to be reviewed by them.)

## Amendment, 2026-12-10: a Garim that is blind to Garim Camera after the extension came into place restarts itself once

### What was found
At the second rehearsal (tag v0.0.2) the maintainer's Mac, updated from 0.0.1 by copying 0.0.2 over it and starting it from Finder, showed the checking line for 15 to 25 s and then "reopen Garim". No log exists from that Mac. The development Mac's rehearsal rows had passed the same update: every one of them had started the host as a child of a shell.

### The fact (measured on the development Mac, M1, macOS 26, on 2026-12-10; the rows are in the macOS lane's note and the logs under `keep/rehearsal-0.0.2/macos-lane/`)
- In a Garim started by Launch Services (`open`, as Finder starts an app) that replaces the installed extension, a first look at the device list (Core Media I/O, `kCMIOHardwarePropertyDevices`) made before the new device exists is answered "not listed", and the process is never told of the device afterwards: six of six natural starts (first looks 0.03 to 0.13 s after "the activation request ended: completed"; `ApprovedNotVisible` 15.5 to 15.9 s after it), with System Settings in front, with Finder in front, and started in the background.
- A host started as a child of a shell is told about a second later: ten of ten (four on the builds of the Launch Services rows, three of those with a bare environment, no terminal streams, the working directory `/` and System Settings in front; six on the morning's measuring build).
- A first look made after the device exists lists it, in both.
- In a Launch Services host a notice of the held device's end arrived (one look off the watch's 5 s grid, one row); which of the two listeners on a held device fired is not shown, so the row does not show that device-list notices reach such a process; it then never lists the replacement. A process that held the old device never lists its replacement (two host rows, to 45 s and 147 s; fresh probes).
- Ruled out as the difference between the two starts: the time of the first look, the streams, the working directory, which application is in front, foreground or background; the environment one way only (a bare environment under a shell still gains the device; a Launch Services environment under a shell was not tried). Not separated from it: being a child of a shell as such, and the camera grant (a Launch Services start of Garim had none on that Mac; the shell rows ran under the terminal's; the maintainer's Mac had the grant and went blind: one report, no log). The cause is not known.
- After a replacement the new device is listed to a fresh look 0.93 to 1.34 s after "completed" (twenty host rows; twelve probe rows 1.02 to 1.52 s); 4 to 5 s once, with eighty probe processes holding the system's camera service busy. The read shows the new copy switched on 0.02 s before "completed" (extracted in nine rows): "in place" and "completed" both come about a second before the device.
- With the gate delayed after "completed" (Launch Services starts, each replacing the extension): no delay: 6 of 6 blind; 250 ms: 1 of 2 blind; 500 and 750 ms: 4 of 4 listed, only because their first call waited inside the system and returned with the device; 1.0 to 3.0 s: 9 of 9 listed (one after its call had waited a quarter of a second); 3.0 s and 1.5 s under eight busy loops: listed.
This ADR's earlier sentence stays for a first approval as inferred (its amendment of 2026-12-09 says so): a process that looked before the extension was approved does not gain its device (closeup's notes; one report: the first install of 0.0.1). What the rows add: the gate of "the gate waits for the extension" opens on "in place", about a second before the device exists, so it most likely opens a Launch Services host into the same gap after a first approval too: inferred from the order of events, not measured.
Not measured: a first approval in the host; the camera's part of any Launch Services row; a camera plugged in under a running Launch Services host (the same arrival case); the maintainer's Mac itself; any Mac but the M1.

### Decided
0. CONSIDERED AND NOT TAKEN FOR 0.1.0: A HOLD BEFORE THE FIRST LOOK. Keeping the gate shut for about 3 s after the extension comes into place would have made the first look come after the new device exists: in the rows every Launch Services start that looked 1.0 s or more after "completed" listed the device at once (nine of nine; and four of four at 500 and 750 ms, only because their call waited), and every one that looked at once went blind (six of six). Three camera-extension hosts hold their first device look for a fixed time after the activation completes ("SimCam": CarGuo/iOS-Simulator-Camera-Extend, MIT, b8603fc, `Sources/SimCamApp/ExtensionActivator.swift` L80-104: 2.0 s; klotzbrocken/RetroMac, GPL-3.0, 1c051e2, `Sources/VirtualCamera/VirtualCameraManager.swift` L565-578: 1.5 s, then lookups 2 s apart; whether it also looks earlier was not read; sapoepsilon/lumix-remote, MIT, 9859776, `macos/App/ExtensionManager.swift` L71-81: 1.5 s). The maintainer chose the restart alone on 2026-12-10 ("가가 나을 것 같네"), as mosaico-cam, camtune and closeup do; so this ADR's "a background schedule or grace period of Garim's own: removed" stands as a decision; its sentence "No project was found that holds device calls back for a first approval" is corrected: SimCam and lumix-remote hold their first use of the device after any activation completes, a first approval included (they were not among the projects read then). The hold remains the first thing to take up if the restart on every update proves a nuisance; its rows are in the macOS lane's note.
1. THE VERDICT. "The extension came into place in this run" is a recorded fact with no timer: set when the request that the replacement callback answered ends "completed", or, when the launch read showed no switched-on copy, the first time the extension is known to be switched on in this run (a read, or this run's request completing; a launch read that failed and later reads the copy as on counts too); an ordinary launch and a restarted Garim never set it. The gate opens exactly as before. The settle of 15 s is waived (the fold's one row still decides `ApprovedNotVisible`, with "in place" and a read of the episode) when the extension came into place in this run and Garim Camera was not listed at the watch's first look after the gate opened and is still not listed at a look after one watch period (5 s), no look in between having listed it, and the read shows the copy on (in either order: when the extension comes into place after the first look has already missed, the check arms then and needs a new look); or when a replacement answered in this run is followed, inside its window, by the loss of a listing the watch's first look had found, still lost a watch period later (the gate's other exits; an update that needs approval; an extension that dies right after an update). An update whose request ran into its cap never sets the fact (its late answer does not set it: since 2026-12-17 the request's delegate is kept at the cap until its last answer; that answer only ends the request's outstanding state, releases the delegate and asks one read. A replacement question that comes after the cap is answered by the kept delegate as any other, by the versions, and the driver does not record it: `replacing` stays as it was, no check is armed, and the "not listed" verdict comes by the settle. What the system did at such a question while the driver released the delegate at the cap, before this change, is not known.): it is judged by the second trigger or the settle. `Finding` does not begin in a replacement, so an update never shows the finding frame. Precedent: closeup judges "stale in this process" from a miss while `systemextensionsctl list` says the extension is on (`App.swift:879-893`, `docs/notes.md:44`); Garim adds one watch period before it judges, because in a replacement the extension reads as on while the device is absent for about a second, and a process that is told of the device (a child of a shell in the rows) lists it within that time. A Mac whose device arrives later than a watch period and would have been announced gets one needless restart: stated.
2. THE RESTART. On the reopen state Garim restarts itself, once: automatically when its window shows its main screen (not Settings, About or Help; not hidden to the tray, not minimised), the frontmost application is neither System Settings nor the system's password dialog (when the frontmost application cannot be read: not on that pass), the keeper is idle, a quit would cut no reader (the tray's quit rule), no settings choice is unsaved, and the process is neither a restarted one nor has attempted before; otherwise the screen stands with a button that does the same without waiting for the frontmost application or for an unsaved choice. From the first pass of the state, and through the restart, the keeper allows no reader start and the window asks for no loop; a loop of this Garim that has not stopped within five seconds fails the restart without a launch. The settings are flushed when the state is reached; the automatic restart waits while a choice is unsaved (a press goes on, and what cannot be written is lost as at an exit); from the release on, this process writes nothing to the settings file. The order on the one pass: record the attempt; seal the settings writers; release the one-instance lock; hide the old window; ask Launch Services for a new instance of Garim's own bundle (so that camera access is Garim's own), with a marker in the merged environment. The launch's answer is not believed (measured: the system answered success for a successor that had already ended): after any answer, or 5 s, the old Garim tries its lock once: held by another, it quits; free, it keeps the lock and says the restart failed. A restarted Garim that is blind never restarts itself: it asks to be reopened by hand. Measured: with the lock released first, 9 of 9 successors took the lock 41 to 100 ms after the call and listed Garim Camera at their first look; with the lock held, 7 of 7 successors ended and no Garim was left.
3. "ONE GARIM PER USER" during a restart: two processes exist for some tenths of a second (the launch's deadline of 5 s, checked on the old process's passes, which come up to a second apart while its window is hidden, bounds it at about 5 to 6 s); only the new one can feed Garim Camera: the old one cannot see the camera, holds no loop, asks for none and allows no reader start; the settings file has one writer. Nothing before the one-instance lock step may touch AppKit or Launch Services.
4. STATED LIMITS: after an update that replaces the extension, and after a first approval, a Garim started as an app goes blind (by the rows for an update, every time; inferred for a first approval) and restarts itself once: the waiting frame for about 5 s, then the window goes and a new one comes (EXPECTED, by the mechanism, since no host has yet run with the rule: `ApprovedNotVisible` about 5.1 to 5.6 s after "completed", against 15.5 to 15.9 s measured without it; the new window about 6 to 7 s after "completed"; worst, the verdict about 15 s after the first look and then the restart's own bounds; when the check's timer cannot be scheduled it fires at once and the verdict then rests on two looks with no time guaranteed between them); after a first approval the restart waits until System Settings is no longer in front; a restarted Garim is blind if the device came later than its own first look (it starts no earlier than one watch period after "completed"; the slowest arrival measured was 4 to 5 s, once, under eighty probe processes); an update that needs the user's approval while the old extension is on: Garim runs on the old device meanwhile; at the approval, perhaps minutes later, that device goes and this Garim is blind by the held-device case: the second trigger speaks about 5 s after the loss when no look had said "not listed" before, else the settle's 15 s; then the restart; the restart happens on every such update, so its own limits are met as often as they occur at all; a start that opened its gate after three failed reads cannot tell a flaky read from a first approval: a first-look miss there reaches the verdict in about 5 s instead of 15 s, and both end in the restart; a button request that replaces an older copy which was never switched on is a recorded replacement, so after its approval the frame reads the update sentence; a restarted Garim that took the lock and then died leaves no Garim; when the lock cannot be tried at that one try (an I/O error) the old Garim quits, and if the successor had died no Garim runs; the old Garim can find the lock free while a slow successor is still inside its 3.5 s of tries, and shows the failed-restart screen: if the user quits it from the tray within those seconds the successor takes the lock and its window opens after the user said Quit; the password dialog's identifier (`com.apple.SecurityAgent`, closeup's) was not seen on macOS 26 (System Settings' was): if it is wrong, a restart can fire while that dialog is in front and take the focus from it when Garim's window had it (nothing can be typed into Garim's setup screens); not seen in the measuring run: the tray with two Garims, a moved window, "Reduce motion" switched on, the camera's part of a restart from the main view; a process hung inside a Core Media I/O call is outside every bound here; a failed launch may show an alert of the system's own; an extension switched off and on under a running Garim (that process held the device): the settle and the restart.
5. NOT TAKEN for 0.1.0, besides 0: holding the gate until fresh probe processes report the new device ( a hidden start argument against ADR-0019, a probe that must tell a failed call from "gone"). Not taken at all: making a blind process see the device without a restart (closeup logged seven attempts; this ADR's 13-minute measurement).

### Precedents for the restart (read at source; `relaunch-precedent.md`)
closeup (Apache-2.0): automatic, one attempt per process recorded before the call, not while System Settings or SecurityAgent is in front (`App.swift:900-925`). The order: Firefox (windows gone, the profile lock released, a new instance asked for, the result awaited: `nsAppRunner.cpp` L6179/L6196, `MacLaunchHelper.mm` L75/L86); Chromium and Sparkle use a waiter process. Launch Services so that the camera grant is the app's own: Chromium `base/process/launch.h:284-290`. Garim's own: the 5 s deadline; not believing the answer; the lock as the sign of life; hiding the old window instead of closing it. OBS does nothing and tells the user they may need to restart.

### A dependency line (the maintainer's yes, 2026-12-10: "응")
`garim-app` depends on winit 0.30 directly, on macOS only, for one builder option: the application is not activated at launch when a restarted Garim must stay behind (measured: it stays behind only with `setActivates(false)` AND winit's activation switched off). No feature beyond what eframe enables; the same crate version, one copy in the lock; no new crate, no new licence. A restarted Garim comes to the front only if Garim's window had the focus before.

### The rehearsal's method (a finding)
Every row of a rehearsal that tests a start launches Garim as a user does, by Launch Services, never as a child of a shell. The development Mac's pass of the 0.0.1 → 0.0.2 update at the second rehearsal is void for that reason.

### Who decided what
The maintainer, 2026-12-10, on the second rehearsal's finding: the restart alone, without a hold ("가가 나을 것 같네", after the account of what other projects do); the five sentences of the screens ("좋아"); the direct winit line ("응"). Entered by the coordinator; the figures were checked by the macOS lane against its rows and the restart's parts by the UI lane against its design; wording to be reviewed by the maintainer. Evidence outside the repository: the macOS lane's rows and logs, and the plans with every red team's findings (`~/.garim-notes/keep/rehearsal-0.0.2/`).

### As built and as measured (2026-12-10; #635, #636, #637, #638)
Where this paragraph and "Decided" above differ, this paragraph says what main does.

- The verdict (#637). The check and the settle are counted from the completion of the replacing request: a check that came due before "completed" is dropped and one fresh period of the reader watch (5 s) is counted from the completion, so a replacement that waited for the user's approval is not judged before its device can be listed. Nothing is waived while the replacing request is still alive: a replacement that has not happened logs no verdict line and is not judged early; the settle time's own verdict is as before (a replacement whose request ended without completing can still show the state after the full settle time). `SetupSnapshot.replacing` is true from a replacement until Garim Camera has stayed listed for one period of the reader watch, counted from "completed" (or from the request's cap) when the camera is listed then, or from its listing when that comes later; false at once when the replacement did not happen (its request failed or ended "after a restart of the Mac"); always false where there is no camera extension. `replacing` false does not mean the listed camera is the new one: that is `listed_stays` (2026-12-17). Measured on the development Mac on 2026-12-11: old copies the system holds as "terminated, waiting to uninstall on reboot" read as not switched on (one switched-on copy beside 143 and then 144 being uninstalled), so such copies do not count as a switched-on copy of other versions.
- The log (INFO, fixed words; the driver's lines have no fields; the restart's and the window's lines carry one field each, a boolean or a fixed word: `front`, `answer`, `frame`): "the first look found Garim Camera" or "the first look did not find Garim Camera", one of the two once per run; "Garim Camera is not listed after the extension came into place"; "the listed Garim Camera went away during the replacement"; "this process does not list Garim Camera" (the verdict: two looks a watch period apart did not list it; the state follows; the line can come once more per later episode while the camera stays unlisted). [Added 2026-12-16: where a restarted Garim reaches that verdict, the window's code writes one warning, once per process, with no field: "a restarted Garim still does not list Garim Camera".] The restart: `restart: the lock is released; a new Garim is asked for` and `restart: a new Garim holds the lock; quitting`. The window: `setup: the window's frame changed` with the frame's name, and, in a restarted Garim, `started by a Garim that restarted itself` (#638).
- The keeper (#635). A start whose demand ended before it began is dropped: `start()` asks again, under the lock it takes to set `Starting`, what the turn asked. Without it the old Garim could have opened the camera after releasing its lock for a successor.
- Measured on the development Mac, main at 823d384, started by Launch Services, the update from 0.0.2 three times: the first look 0.055 to 0.131 s after "completed" and not finding the camera; the verdict 5.305 to 5.319 s after "completed" (expected above: 5.1 to 5.6 s); the restart asked for 1 ms after the verdict and the new Garim holding the lock 0.16 to 0.27 s later; two processes for under half a second (the process list was sampled every 0.25 s); from the old Garim's start to the new one holding the lock about 7.4 to 8.5 s; the new one alone and alive about 50 s later; never a second restart; no WARN and no ERROR in the first Garim's log. An ordinary start, three times: the camera found at the first look, no restart. Against it stand the six rows of the unfixed 0.0.2 on the same Mac (15.5 to 15.9 s to the state the reopen screen shows, and no restart).
- Not shown by those rows: the restarted Garim's own log lines (a Garim started by the restart writes its standard error nowhere; it is shown by the process count and by a fresh start afterwards finding the camera); the window itself (no session can see Garim's window on that Mac); the camera's part of a restart (a Garim started by Launch Services has no camera grant there); a first approval; a reader left on the old Garim Camera across an update (the new Garim can open its feed on the old device before the replacement takes it away: reachable by the code, never measured).
- A further stated limit: at the slowest listing measured (4 to 5 s after "completed", once, with the system's camera service kept busy) the verdict can come just before the listing; the result is one needless restart, whose successor lists the camera.

## Amendment, 2026-12-16: equal versions keep the installed copy; a replaced copy that macOS does not start

Entered by the coordinator as this ADR's owner; self-approved under the
maintainer's delegation of 2026-12-02 where it is the coordinator's own,
and on the maintainer's word where one is quoted; wording to be reviewed
by the maintainer.

**Replacing an installed copy.** Garim's rule is unchanged: the two
version strings differ, replace; equal, keep. What changes is how often
they differ: in release bundles, only when a release carries an
extension version different from the installed copy's (ADR-0019's
amendment of this day); development builds still replace at every
build. "A fix needs a new version" means the extension's version.

Apple's reference says the delegate is asked when CFBundleVersion or
CFBundleShortVersionString differ, and, with System Extension developer
mode on, always; it says nothing of what the system does when they are
equal. Measured on 2026-12-16 on the development Mac (Apple M1, macOS
26.6.2; System Extension developer mode off; System Integrity Protection
in a custom state; one Mac; no restart of the Mac between), with two
notarised bundles from one toolchain whose extensions differ by one log
word and have equal version strings: the system did not ask the
delegate, staged nothing and kept the installed copy (its own log:
"activateDecision found existing entry of same version"); a newer host,
started by hand once by Launch Services (`open -n`), found the camera at
its first look and did not restart; after the maintainer switched the
extension off and on once in System Settings, the system started the
kept copy again, not the bundle's, and one more start of the newer host
found it. An automatic update start was not measured. The rows owed
before 0.1.0, and what cannot be measured here, are listed in ADR-0019's
amendment of this day.

**A replaced copy that macOS does not start.** On 2026-12-15, on a
second Mac of the same macOS and the same settings, the 0.0.4
rehearsal's extension replaced an earlier one without a prompt, the
system listed it as activated and enabled, and its process was not
started: no Garim Camera. Garim waited, restarted itself once, and
ended on its last set-up screen. The maintainer switched Garim Camera
off and on in System Settings and then quit and opened Garim; that
cured it, without a restart of the Mac. On the development Mac that
afternoon the 0.0.4 extension replaced 0.0.0 and was replaced by it
again; both times it was started. The cause is not known, and the
second Mac's log held no line of the system's extension daemon for that
hour when it was read a day later.

The same state is reported by others. OBS issue 10381 (open since March
2024; a contributor: "caused by the extension updating successfully, but
macOS failing to start the updated version", with the advice to log out
and in; reports there on macOS 14 and on 26.6, one of them cured when
the reporter wrote "Removed OBS Virtual Camera. Enabled OBS Virtual
Camera."). Apple Developer Forums thread 702066 (macOS 12.3; a launch
error in that case; no reply from Apple) and thread 756234 (14.5 and
26.3.1; Apple's engineer asks for a bug report). An OBS forum thread
(196433; macOS 27.0), where nothing short of removing the extension in
System Settings, restarting the Mac and installing again helped. So the
cures differ by machine: the switch, logging out and in, a restart of
the Mac, and in one report only removal, a restart and a new install.

Garim cannot start the extension and does not do the cure itself: a
deactivation request raises an authorisation prompt the app cannot
avoid (Touch ID in the report of Developer Forums thread 756369; Apple's
engineer there: it cannot be avoided) and may need a restart (Apple's
reference for `deactivationRequest`); no host that was read deactivates
and activates by itself. So: the driver's states stay as they are ("a
copy is switched on and this process does not list the camera" is all
it can know, whatever the reason); the last set-up screen, which told
the user to quit and open Garim, tells what helps instead, in the order:
switch Garim Camera off and on; quit and open Garim; restart the Mac;
and the help page carries the last resort, removal, a restart and a new
install
(`docs/ui-spec.md`). A diagnostic for the next occurrence is taken at
once and before the cure (the system's log of its extension daemon and
of the launch service around the replacement); a day later it may be
gone.


## Amendment, 2026-12-21: a release Garim outside `/Applications/Garim.app` goes on and says so

A release Garim that does not run from `/Applications/Garim.app` and
finds a Garim Camera installed goes on with it (the gate's "the driver
cannot say: not an installed bundle" case of the amendment of
2026-12-09, written for development runs, is also the decided
behaviour for such a copy) and says, on its main screen and on its
Version screen, that it cannot update itself (`docs/ui-spec.md`).

Found in the update rehearsal of that day: a quarantined Garim started
from its disk image, or copied into Applications by anything but a
drag in Finder, is run by macOS from a random read-only place
(translocated); it covered, used the older installed extension, never
replaced it, would never install an update, and its Version screen
said "up to date". The rule that decides is the updater's own ("the
install place was read and it is not `/Applications/Garim.app`"), so
nothing new is detected; the set-up's wider rule (any `.app` under
`/Applications`) is left as it is, because narrowing it would stop a
renamed or nested Garim from installing its camera: such a copy is
told on the Version screen.

Considered: blocking the camera until Garim is moved, which the one
precedent read on that point does (OBS blocks its virtual camera
outside `/Applications`, even where an older extension would work);
and moving itself (LetsMove, LuLu), which needs an administrator's
password where `/Applications` cannot be written, and Garim asks for a
password nowhere (ADR-0029). No precedent was found in favour of "the
camera goes on"; Camo, NDI and Loopback were not searched. Decided by
the coordinator against that precedent, for the product's purpose
(maintainer, 2026-12-03: a cover that fails to appear is a failure as
a bare face is): a user minutes before a call is served by a cover
that works and a sentence. The cover policy is unchanged. The
maintainer was told the same day and may reverse it.

Costs: a new host runs with an older extension for as long as its user
leaves it so (the amendment of 2026-12-10 already accepts that pairing
during an update that waits for approval), so a release that changes
what the two exchange must not rely on it (`docs/release.md`, "Before
a tag"); the strip can be closed and the tray says nothing; a Garim at
`/Applications/Garim.app` that its user cannot write also never
updates and says so only when a newer version is found.

## Amendment, 2026-12-27: the start on demand on macOS (item 2), as it is built

Status: in work; (entered by the coordinator on 2026-12-27 on the maintainer's word of that day, "최대한 다 구현하고 공개"; wording to be reviewed by them). Decided where a decision was the coordinator's;
what is the maintainer's is named at the end.

**What was missing.** Item 2 ("the first reader starts the host without a
window") was never built on macOS, and the host half (a start by a camera
that stays, bound to the reader count, and quits 30 s after the last
reader) on no system: a host started with `--started-by-camera` ended at
once. With Garim quit, a reader of Garim Camera saw an even grey and
nothing started (the maintainer, 2026-12-27; five reader programs seen).

**Measured first (three probes on the development Mac, macOS 26; scratch
branches, never merged).** A camera extension cannot start anything
itself (no exec, no Launch Services; it runs as a system role account).
Its `notify_post` at a stream's start reaches the user's session. A
per-user agent that the host registers with `SMAppService.agent`,
carrying a launch event on that notification and running the host's own
binary with `--started-by-camera`, is started by launchd with no Garim
running; that Garim holds the camera permission and fed Garim Camera 5 s
after the reader's open, with no prompt. The registration shows one
banner ("앱 백그라운드 활동") and a row with a switch under Login Items &
Extensions, and asks for no approval. A start must take its launch event
first, or launchd starts it again every 10 s. After Garim's own kind of
install (the bundle renamed in /Applications) the registered agent
starts the new build with nothing registered again. Switching the item
off kills a job-started Garim at once and nothing starts afterwards. A
user's open of Garim while a job-started Garim runs reaches that process
as a reopen.

**The shape (pieces A to F; E last).**
- The extension posts one Darwin notification where its reader count
  leaves zero; it carries nothing but its name. Any local process can
  post it (a spurious start: a Garim that finds no reader and quits by
  the rule below) and can observe it (learning when a reader started, as
  the device's running state already tells): accepted.
- A start by a camera takes its launch event before the one-instance
  lock, then the lock, then asks whether its session is on the console
  (not: one log line, the lock released, exit).
- It asks nothing of the set-up driver at launch (a reading-only handle:
  the extension's state is read, no activation is submitted, so an
  extension a reader holds is never replaced by such a start); it reads
  camera access and never asks until its window was shown; it shows no
  window by itself; it neither checks for an update nor sweeps the
  update directory until the user first opens its window.
- Reader starts keep the tray's condition: with no tray item no loop
  starts and the reader sees the driver's own picture. (What a Garim
  with no tray and no visible window should do stays the maintainer's.)
- It quits after 30 s not busy: a reader count known zero; a count that
  cannot be read with no loop (no precedent found: systemd, PulseAudio,
  geoclue and Apple's pages count known clients only); a reader counted
  with no tray. With a reader counted, the tray present and no loop (a
  start that failed) it stays for as long as the reader is counted. Not
  while a restart, a quit, an install or a download is in hand.
- "The window is first shown by the user" ends all of this for that
  process: asking for camera access is allowed, the quit clock is off for
  good, the update's check and sweep run as at any start, and a restart's
  successor no longer inherits "started by a camera".
- The registration (piece E): by a Garim not started by a camera, from
  the installed bundle, once this run's read has shown a switched-on
  extension and the user has asked to see the window: status never
  registered: one register call; enabled: left, also after an update;
  switched off by the user: left for ever. Never from an unattended
  update's start (the banner would tell of it). No unregistration.

**As built (2026-12-28; #1006, #1019; the registration, piece E, #1024).**
The registration as built: once in a run, when a read has shown the camera
extension switched on and the user has asked to see Garim's window (opened
Garim, opened it again, or chose Open, Settings or Help in the tray), in a
process not started by a camera reader and from the installed bundle, and
only when the system knows no registration (status 0 or 3); an enabled
agent, one the user switched off and an unknown status are left; it never
retries and never unregisters. Seen on macOS 26 (an M1), on the merged
code: a user's start registered (status 1; the system's banner; the row
"Garim.app" under Login Items & Extensions); a second run left it; a start
marked as an unattended update's registered nothing until the tray's Open,
then in 1.5 s; with the registered agent a reader's open started a quit
Garim in 2.4 s, and it quit 31.5 s after the reader's quit; the switch off
in System Settings: the job gone, status 2 left alone, no start by a
reader; a start right after the bundle was renamed out and in registered
at the one call in 1.3 s with no error. Not seen: macOS 14 and 15; a true
status 3; a registration that answers an error (the warning path is not
tried by hand); whether a log-in's "reopen windows" starts Garim as a
plain start (it would then show the window and register). Limits: a window
shown unasked, minimised and restored from the Dock tells nothing; in the
run an unattended update starts, nothing is registered until the next
opening; a Garim a camera started never registers; dragging Garim to the
bin leaves the system's registration.
The host started with `--started-by-camera` on macOS opens Garim with its
window HIDDEN (not without one). The first show the user causes (the
tray's Open, Settings or Help, opening Garim again, or the quit question,
which a close request that meets a counted reader raises as in any Garim)
makes the run an ordinary one. A camera start whose camera access is
undetermined or refused counts no reader (the source reports the count as
unknown), opens no camera, raises no prompt and ends after 30 s; opened
then, it shows the set-up's access step and starts no loop by itself: the
step's button asks the system, and after the grant the loop starts as in
any first run. When the driver's state asks for a restart of Garim, an
unopened camera start shows nothing, starts no loop, never restarts
itself and ends after 30 s; each first reader starts one again; the
user's next open meets the restart question. After a camera-started
Garim has ended under a reader that keeps reading (a quit, a crash, the
30 s end with no tray), nothing starts it again until that reader's
stream goes through zero or the user opens Garim: the extension posts
only where its reader count leaves zero. Seen on the development Mac
with a signed host (macOS 26, M1, Photo Booth): one start per reader's
open, no window, fed 1.7 to 2.0 s after the start's first log line (the
source's first make 1.1 to 1.4 s); ended 30.2 to 30.5 s after the loop's
stop; no start in a minute under a reader that kept reading after a kill
or a quit, one start when its stream was toggled; access undetermined or
refused: ended after 30 s under the open reader; the loop 0.56 s after
the grant. Not seen: macOS 14 and 15, a start after a log-in, a second
session, sleep and wake, the registered agent. Since #1021 (2026-12-28) the 30 s are counted only on a
fresh view of the keeper: an idle pass counts when the keeper has
finished a turn since the pass before, or its thread has ended; a busy
pass or a wake starts the count again. So the clock does not run while
the keeper has not yet looked (its first turn makes the source: 1.1 to
1.4 s measured, bounded by nothing). Limits of that rule: a keeper
blocked for good keeps a camera-started Garim (no watchdog); the end
stretches if the keeper's turns come less often than the window's
passes; the 30 s end has not been timed on a Mac with this rule.

**Stated limits.** With a start on demand and no tray item, the reader
sees the driver's picture although a Garim process exists for up to 30 s.
A camera start with a fault to tell (access refused, camera busy) and no
tray says nothing. A user who only ever lets readers start Garim is told
of no update until they open the window. "Enabled: left" after an update
rests on one measurement on macOS 26, against Apple's header's advice to
register again: on macOS 14 and 15 it is not seen (if it fails there, a
reader's open starts nothing after an update; opening Garim by hand
works). Dragging Garim to the bin leaves the registration (item 6's "and
removed with it" asks for a removal step that is not built). Two users
logged in, a managed Mac, an update that changes the agent's property
list: not seen. Windows: the shipped filter does not start the host
(ADR-0019's conditions); nothing changes there.

**Precedent.** Apple's own agents have this shape (application
executables started by `com.apple.notifyd.matching`, no `KeepAlive`, no
`RunAtLoad`, session type Aqua: IOUIAgent, PowerChime,
SoftwareUpdateNotificationManager); no open-source project was found
that pairs `SMAppService.agent` with launch events; OBS's camera
extension shows a bundled picture and starts nothing; firezone registers
when not enabled and leaves "requires approval" alone, which Garim
follows.

**The maintainer's word (2026-12-27, to the question whether the background
item is registered by default, put with the recommendation "yes": "전부
권고대로 진행"):** the item is registered by default, in the shape above
(piece E); no switch in Garim's Settings. A user who switches it off in
Login Items & Extensions is left alone.

## Amendment, 2026-12-29: rule 3 ends the camera, it does not drop it (ADR-0032)

Rule 3 ("Release at once") closed the camera by dropping it, and the keeper took the drop's return for the close. With ADR-0032 the camera is ENDED (`Ends::end`), not dropped, before the loop's threads are joined, and a start waits for `Ended`: while an end is pending no start is made (ADR-0032, point 11). The times this record states for the close (the close beginning 0.5 to 2.1 s after the count reads zero) are unchanged; what changes is that the end's outcome is known and said. Built by the keeper's slice L2b; not built at this writing. (Entered by the coordinator; wording to be reviewed by the maintainer.)

## Amendment, 2026-12-31: keeping a loop for a reader does not need the tray (issue #1125)

Only a START for a reader needs reader starts to be allowed, which the app allows only while its tray is present. A loop that runs is kept for a counted reader after the window is hidden, with or without a tray, while it feeds or is within its start allowance (one that fed nothing for longer than that while the window is not shown is released): taking it away at the hide would cut an application's video in a call, which this record guards against. What is sent meanwhile is bounded as before (on Windows no bare face by a setting while the window is not shown or the tray's presence is lost). ADR-0032's amendment of 2026-12-31 follows this rule for a start under way: with a reader counted, a hide during the start does not give it up. Kept for 0.1.0 by the maintainer (2026-12-31: "전부 권고대로", to the recommendation of issue #1125). The open question, whether a Garim with no tray may start or keep a loop for a reader at all, is decided once, for starting and keeping together, when the tray's absence is next looked at on a device. (Entered by the coordinator; wording to be reviewed by the maintainer.)
