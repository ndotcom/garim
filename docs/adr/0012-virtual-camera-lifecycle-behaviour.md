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
     process (akvirtualcamera starts its service this way). B2 measures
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
   - Any local process can post that notification or start the host:
     accepted, since such a start opens no camera and ends after 30 s.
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
  at best; after the extension was switched off and on, or updated, the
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
old. Its stated bound is ADR-0021's (about three seconds with no reader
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
item 2. It names the readers that start nothing (session 0, below medium
integrity, an AppContainer, another user than the session's, an elevated
or restricted token, registry virtualization) and the one rule under "the
first reader starts the host" that item 2 did not have: a streaming run
the host has served does not start it again, so a quit during a call stays
quit for that run. It also answers, for the filter's side, "when a start
that a reader asked for is tried again after it failed": at the reader's
next run, and in one process not sooner than ten seconds after the last
start.
