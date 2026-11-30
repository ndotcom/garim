---
status: "proposed"
date: 2026-11-30
decision-makers: [project owner]
consulted: [docs/ui-spec.md sections 6, 9, 10; roadmap task 0.8; ADR-0005, 0007, 0008, 0009, 0011]
informed: [contributors]
---

# How Garim Camera behaves around the host's life: always listed, host resident, camera released at once

## Context and Problem Statement

The UI specification's reviews raised behaviour no ADR decides
(`docs/ui-spec.md` section 10, items 1 to 5 and 8): what an application
sees when Garim is not running, who starts the host, when the physical
camera is let go, how use of another camera is noticed, what happens on
wake, and when start at login is registered. Items 6 and 7 wait for
phase 3.

## Decision Drivers

- Invariant 1: start-up, wake and errors send a neutral frame.
- The real camera is open only while needed (ADR-0008: let go within one
  second of the last reader leaving).
- A driver loaded into another application must not surprise its user.

## Considered Options

Who starts the host: (a) the driver launches it when an application opens
the camera; (b) the driver signals a running host; (c) the host is
resident from login. Releasing the camera: (i) at once; (ii) after a grace.

## Decision Outcome

1. **Always listed** (macOS, Windows). Once installed, Garim Camera is
   listed whether or not Garim runs and across restarts, and the driver
   itself shows the "Garim is not running" frame of ui-spec section 9: the
   icon and one line of text, as pictures made at build time from the
   fluent strings, one per shipped language, chosen by the system language
   with English as fallback. The driver contains no text rendering. Linux
   is deferred to B3's transport ADR, which owns item 1 there (with Garim
   quit, no code of ours runs).
2. **Resident host, option (c).** The host starts at login, stays in the
   tray and opens no camera until a reader or its own preview needs one.
   No driver launches or wakes a process. Accepting this ADR amends
   ui-spec 10.2 ("starts the host where the OS allows it"): Windows would
   allow it, but the filter runs inside the reading application, and macOS
   has no documented route. The start-at-login switch in Settings stays the
   user's; with it off, or after quitting Garim, applications show the
   "not running" frame, whose text tells the user to open Garim.
3. **Release at once, option (i)**, Garim's own rule against both
   precedents read (5 s and 30 s graces): the camera light going off when
   the call ends is the user's proof, and ADR-0008 allows one second. The
   host closes the physical camera when the reader count is zero and its
   preview is closed, and reopens it on demand. Phase 3 measures whether
   browsers that reopen the camera while renegotiating make this flap; if
   so, this ADR is amended with a grace no longer than the measured gap and
   under one second.
4. **Normal-camera monitor.** It watches every video device except Garim
   Camera, following devices plugged in and removed. macOS: listeners on
   each device's "running somewhere" property and on the device list;
   Windows: the sensor activity monitor; Linux: decided in B3 (a scan of
   open files misses applications reading through PipeWire). While the
   host itself holds a camera, that camera's state is "in use by Garim" and
   other readers of it cannot be told apart. A state that cannot be read is
   "unknown", never "not in use", and the notice is then not shown. The
   application's name is shown only where the system gives it (macOS does
   not).
5. **Wake.** The host listens for the system's sleep and wake notices
   (the workspace notifications on macOS, power broadcasts on Windows,
   logind on Linux). On sleep it stops capture and inference; on wake it
   sends the neutral frame until the first frame processed after wake.
   Each transport drops frames queued across sleep: ADR-0011 does on
   macOS, and the Windows and Linux transport ADRs must.
6. **Start at login** is offered and registered only once the driver is
   installed (macOS: the extension is activated), and removed on
   uninstall; a resident host without a camera to serve has no purpose. No
   project read ties the two; this is Garim's own rule. Linux, where
   PipeWire needs no install step, is B3's to define. The API or crate is
   A4's choice (ADR-0007).

### Consequences

- Good, because an application never finds the camera missing or sees a
  stale or uncovered frame around start, stop, sleep or wake, and no
  driver starts programs.
- Bad, because a resident host costs a process from login (its idle
  budget, under one percent of a core, is a roadmap exit criterion), and a
  user who turns start at login off must open Garim before a call.
- Bad, because the monitor is blind to a second reader of the camera the
  host holds, and cannot name the application on macOS.
- License consequence: none; no code or dependency is taken here.

### Confirmation

Tests named in the lanes: `the_camera_is_closed_when_the_last_reader_leaves`,
`the_preview_keeps_the_camera_open`,
`wake_sends_neutral_until_the_first_new_frame`,
`an_unreadable_camera_state_is_unknown`,
`login_start_follows_the_driver_install_state`, and the drivers' "not
running" frame test in CI (roadmap phase 1); the phase 3 checklist
measures release time and the renegotiation gap per application.

## Pros and Cons of the Options

- **(a) Driver launches the host.** akvirtualcamera's bridge starts its
  broker from inside the reading process. Bad: a camera driver starting
  programs inside a meeting application; no route on macOS.
- **(b) Signal a running host.** Microsoft's sample signals a tray
  application and does not launch it: this is (c) plus a signal, which the
  reader count already is.
- **(c) Resident host.** NVIDIA Broadcast stays resident and sleeps; OBS
  launches nothing from its drivers.
- **(ii) A grace.** WirePlumber waits 5 s, NVIDIA Broadcast 30 s. Bad: the
  camera light stays on after the call, beyond ADR-0008's second.

## More Information

Every precedent above, with repository, commit and lines, is in
`research_notes/가림 캠 필터 공개코드 조사/virtual_camera_lifecycle.md`
(placeholder pictures, host start, release timing, monitors and their
blind spots, sleep and wake, start at login) and
`camera_in_use_auto_activation.md`. Not researched: systemd or D-Bus
activation on Linux (B3). Relates to ADR-0004, ADR-0008, ADR-0011.
