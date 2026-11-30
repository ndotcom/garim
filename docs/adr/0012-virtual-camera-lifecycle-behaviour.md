---
status: "proposed"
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
program appear quietly when the camera is used, leave by itself
afterwards, and stay when started by hand.

## Decision Drivers

- Invariant 1: start-up, wake and errors send a neutral frame.
- The real camera is open only while needed (ADR-0008: one second).
- Nothing of Garim runs when nobody uses it, where the system allows.

## Considered Options

Who starts the host: (a) on demand, when an application reads the camera;
(b) resident from login, sleeping; (c) only by hand.

## Decision Outcome

Chosen option: (a), which is ui-spec 10.2 as written. Decided now: (a),
the rules below, and both macOS shapes; the spike only picks between them.

1. **Always listed** (macOS, Windows; Linux: B3). The driver shows two
   pictures of its own. While a start is under way it shows the neutral
   frame; if no host frame has come when the start-up allowance ends, and
   whenever no start is under way, it shows "Garim is not running"
   (ui-spec 9), a picture made at build time from the fluent strings by
   lane A4, one per shipped language, chosen by the locale the driver
   sees. The allowance is set from the start-up time phase 2 measures.
2. **On demand.** The first reader starts the host without a window; the
   start request carries nothing. The host learns how it was started (the
   launch event on macOS; an argument from the filter or the agent
   elsewhere). Started this way it opens the camera only while the reader
   count of ADR-0011 is above zero, and quits 30 s after the count returned
   to zero, with its timers stopped meanwhile; a reader arriving in that
   time cancels the quit, and one arriving during exit starts it again.
   Started by the user, or once its window was opened, it stays. One
   instance runs per user. The "start at login" row of ui-spec 7 becomes
   "keep Garim in the tray", off by default.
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
     starts the agent on a stock Mac; what happens with several users
     logged in is its open question.
   - Any local process can post that notification or start the host. That
     is accepted: such a start opens no camera and ends after 30 s.
     Accepting this ADR amends ADR-0010's operating-system row to name the
     notification centre for this request.
3. **Release at once.** The host closes the physical camera when the
   reader count is zero and its preview is closed: Garim's own rule, since
   the camera light going off is the user's proof. WirePlumber suspends
   after 5 s and NVIDIA Broadcast sleeps after 30 s. If phase 3 finds
   browsers renegotiating make it flap, a grace under one second is added.
4. **Normal-camera monitor.** It runs only while the host runs, watches
   every video device but Garim Camera, and treats an unreadable state as
   "unknown" (no notice). A camera the host holds is "in use by Garim".
   macOS reads again after the host releases its camera. So the notice of
   ui-spec 6, which warns that a meeting is using the normal camera, no
   longer appears by default: in that case nothing of Garim runs. It
   appears with the tray setting on.
5. **Wake.** On sleep the host stops capture and inference; on wake it
   sends the neutral frame until the first frame processed after wake.
   Each transport drops frames queued across sleep (ADR-0011 on macOS).
6. **Registration.** What starts the host, and the tray setting's login
   item, are registered only after the driver install succeeded and are
   removed with it (ui-spec 10.8; lanes A4 and B1 to B3).

### Consequences

- Good, because nothing of Garim runs between calls (macOS: with the
  first shape), and an application never finds the camera missing.
- Bad, because each call starts with the neutral frame while the host
  starts, and the normal-camera notice is lost in its main case.
- Bad, because a driver starting a program inside the reader (Windows) is
  what security software may distrust.
- License consequence: none; no code or dependency is taken here.

### Confirmation

Tests in the lanes: `the_host_quits_after_the_last_reader_unless_user_started`,
`a_reader_arriving_before_quit_cancels_it`,
`a_spurious_trigger_does_not_open_the_camera`,
`the_camera_is_closed_when_the_last_reader_leaves`,
`wake_sends_neutral_until_the_first_new_frame`,
`an_unreadable_camera_state_is_unknown`,
`every_shipped_language_has_a_not_running_picture`; B1's spike; phase 3
measures start-up, release and the renegotiation gap. Accepting this ADR
edits ui-spec 6, 7, 9 and 10 and the drivers' host-absence rules.

## Pros and Cons of the Options

- **(a)** Camo started its application when its camera was opened (2020,
  a DAL plug-in). The 30 s is systemd's idle exit for activated services;
  NVIDIA Broadcast sleeps after 30 s but stays. No camera program found
  quits by itself, so the quit is Garim's own.
- **(b) Resident.** NVIDIA Broadcast; Microsoft's Media Foundation sample.
  Bad: a process from login for a tool used in calls. Kept as the setting.
- **(c) By hand.** OBS. Bad: the user meets "not running" inside a call.

## More Information

Precedents with repository, commit and lines where recorded:
`research_notes/가림 캠 필터 공개코드 조사/virtual_camera_lifecycle.md`
(section 7: starting on demand) and `camera_in_use_auto_activation.md`.
Relates to ADR-0004, ADR-0008, ADR-0010, ADR-0011.
