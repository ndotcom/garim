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
  starts, the normal-camera notice is lost in its main case, and security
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
