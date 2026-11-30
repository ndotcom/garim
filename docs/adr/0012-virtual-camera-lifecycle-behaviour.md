---
status: "proposed"
date: 2026-11-30
decision-makers: [project owner]
consulted: [docs/ui-spec.md sections 6, 7, 9, 10; roadmap task 0.8; ADR-0005, 0007, 0008, 0009, 0011]
informed: [contributors]
---

# Garim Camera is always listed; the host starts when the camera is read and quits when it is not

## Context and Problem Statement

The UI specification's reviews raised behaviour no ADR decides
(`docs/ui-spec.md` section 10, items 1 to 5 and 8): what an application
sees when Garim is not running, who starts the host, when the camera is
let go, how use of another camera is noticed, what happens on wake, and
start at login. The maintainer asked on 2026-11-30 that the tray program
appear quietly when the camera is used and leave by itself afterwards,
and stay when started by hand. Items 6 and 7 wait.

## Decision Drivers

- Invariant 1: start-up, wake and errors send a neutral frame.
- The real camera is open only while needed (ADR-0008: one second).
- Nothing of Garim runs when nobody uses it, where the system allows.

## Considered Options

Who starts the host: (a) on demand, when an application reads the camera;
(b) resident from login, sleeping; (c) only by hand.

## Decision Outcome

Chosen option: (a), which is ui-spec 10.2 as written.

1. **Always listed** (macOS, Windows). Once installed, Garim Camera is
   listed whether or not Garim runs, and the driver itself shows the "Garim
   is not running" frame of ui-spec section 9: pictures made at build time
   from the fluent strings by lane A4 with the UI's own text stack, one per
   shipped language, chosen by the system locale the driver sees, English
   as fallback. No text rendering in the driver. Linux: B3's transport ADR.
2. **On demand.** When the first reader appears and the host is not
   running, the host is started without a window. Until its first
   processed frame the reader sees the neutral frame. It quits 30 s after
   the last reader left, unless the user started it or has opened its
   window since. A setting, off by default, keeps Garim in the tray from
   login instead (the "start at login" row of ui-spec 7).
   - Windows (DirectShow): the filter starts the host as a detached
     process when a reader starts streaming, as akvirtualcamera does. B2
     measures job objects and antivirus behaviour first.
   - macOS: the extension posts a system-wide notification when its reader
     count leaves zero, and a per-user launch agent registered for that
     notification starts the host; no process is resident. This is
     untested from a camera extension, so a spike measures it first. If it
     does not work, a small per-user agent listens for the reader-count
     property of ADR-0011 and starts the host, which is what Apple's
     engineers advise. With several users logged in, only the session that
     owns the console starts it.
   - Linux: decided in B3; the research found no way without a resident
     process for v4l2loopback.
3. **Release at once.** The host closes the physical camera when the
   reader count is zero and its preview is closed. This is Garim's own
   rule against the graces read (5 s, 30 s): the camera light going off is
   the user's proof. The 30 s in item 2 is the program's life, not the
   camera's. If phase 3 finds browsers renegotiating make the camera flap,
   a grace under one second is added by amending this ADR.
4. **Normal-camera monitor.** It runs while the host runs and watches
   every video device except Garim Camera, following plug and unplug
   (macOS: listeners on each device's "running somewhere" property and the
   device list, read again after the host releases its camera; Windows: the
   sensor activity monitor; Linux: B3). A camera the host itself holds is
   "in use by Garim". An unreadable state is "unknown", never "not in use",
   and then no notice is shown. With the host not running, nothing watches:
   the notice of ui-spec 6 exists only during a call through Garim Camera
   or with the tray setting on.
5. **Wake.** On sleep the host stops capture and inference; on wake it
   sends the neutral frame until the first frame processed after wake.
   Each transport drops frames queued across sleep (ADR-0011 on macOS).
6. **Install and removal** register and remove what starts the host (the
   launch agent on macOS), together with the driver.

### Consequences

- Good, because nothing of Garim runs between calls (macOS: if the spike
  passes), and an application never finds the camera missing.
- Bad, because each call begins with the neutral frame for as long as the
  host takes to start (measured in phase 2), and the normal-camera notice
  cannot appear when Garim is not running.
- Bad, because a driver starting a program inside the reading application
  (Windows) is what security software may distrust.
- License consequence: none; no code or dependency is taken here.

### Confirmation

Tests in the lanes: `the_host_quits_after_the_last_reader_unless_user_started`,
`the_camera_is_closed_when_the_last_reader_leaves`,
`wake_sends_neutral_until_the_first_new_frame`,
`an_unreadable_camera_state_is_unknown`,
`every_shipped_language_has_a_not_running_picture`; the macOS spike; phase
3 measures start-up time, release time and the renegotiation gap.
Accepting this ADR edits ui-spec 6, 7 and 10.

## Pros and Cons of the Options

- **(b) Resident.** NVIDIA Broadcast and Microsoft's Media Foundation
  sample keep a tray process. Bad: a process from login for a tool used in
  calls only. Kept as the setting, and as the fallback shape on macOS.
- **(c) By hand.** OBS's way. Bad: the user meets the "not running" frame
  in a call and must leave it to start Garim.
- 30 s before quitting is systemd's idle exit for activated services;
  GApplication has the same idea. No virtual camera read quits by itself.

## More Information

Precedents, with repository, commit and lines where recorded:
`research_notes/가림 캠 필터 공개코드 조사/virtual_camera_lifecycle.md`
(section 7 for starting on demand) and `camera_in_use_auto_activation.md`.
Relates to ADR-0004, ADR-0008, ADR-0011.
