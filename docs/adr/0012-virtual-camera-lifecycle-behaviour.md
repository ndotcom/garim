---
status: "proposed"
date: 2026-11-30
decision-makers: [project owner]
consulted: [docs/ui-spec.md section 10, roadmap task 0.8, ADR-0004, ADR-0008, ADR-0011]
informed: [contributors]
---

# How Garim Camera behaves around the host's life: listed always, host resident, camera released at once

## Context and Problem Statement

The reviews of the UI specification raised behaviour that no ADR decides
(`docs/ui-spec.md` section 10, items 1 to 5 and 8): what an application
sees when Garim is not running, who starts the host, when the physical
camera is let go, how "another camera is in use" is noticed, what happens
on wake, and when start at login is registered. Lanes A and B need the
answers before they build. Items 6 and 7 wait for phase 3.

## Decision Drivers

- Invariant 1: start-up, wake and errors send a neutral frame.
- The user's real camera is open only while it is needed (ADR-0008: let go
  within one second of the last reader leaving).
- A driver loaded into another application must not surprise its user.
- ADR-0011 fixes the macOS mechanics (placeholder, reader count).

## Considered Options

For "who starts the host": (a) the driver launches the host when an
application opens the camera; (b) the driver signals a host that is
already running; (c) the host is resident from login and sleeps.
For "when the camera is released": (i) at once; (ii) after a grace period.

## Decision Outcome

1. **Always listed.** Once installed, Garim Camera is listed whether or not
   Garim runs, and across restarts; the driver shows its own "Garim is not
   running" frame from its own resources. macOS: the extension's
   placeholder (ADR-0011). Windows: a registered filter with a built-in
   frame. Linux: the B3 transport ADR says how the device persists.
2. **Resident host, option (c).** The host starts at login, stays in the
   tray and opens nothing until a reader appears. No driver launches or
   wakes a process. On macOS there is no documented way for a camera
   extension to start its application; on Windows the filter runs inside
   the reading application, and starting programs from there is what this
   driver must not do.
3. **Release at once, option (i).** When the reader count reaches zero the
   host closes the physical camera immediately and reopens it for the next
   reader. Phase 3 measures whether browsers that reopen the camera while
   renegotiating make this flap; if they do, a grace period is added by
   amending this ADR with the measured gap. After the release the
   normal-camera monitor reads its state again, because the host's own use
   has just ended.
4. **Normal-camera monitor.** It watches every video device except Garim
   Camera and follows devices that are plugged in or removed. macOS: a
   listener on each device's "running somewhere" property and on the
   system's device list. Windows: the sensor activity monitor. Linux: the
   device's open state as ADR-0008 describes. A reading that cannot be
   taken is "unknown", never "not in use", and the UI then says nothing
   rather than claim the camera is free.
5. **Wake.** The host listens for the system's sleep and wake notices. On
   sleep it stops capture and inference. On wake it sends the neutral
   frame until the first frame processed after wake; nothing captured
   before sleep is sent. The macOS extension drops frames queued across
   sleep by itself (ADR-0011).
6. **Start at login** is registered only when the driver is installed (on
   macOS: the extension is activated) and is removed when it is
   uninstalled. Without a camera to serve, a resident host has no purpose.
   The crate or API is A4's choice (ADR-0007).

### Consequences

- Good, because an application never finds the camera missing, and never
  sees a stale or uncovered frame around start, stop, sleep or wake.
- Good, because no driver starts programs.
- Bad, because a resident host costs a process from login; its idle budget
  (under one percent of a core) is a roadmap exit criterion.
- Bad, because a user who quits Garim sees the "not running" frame until
  they start it again; the frame says so.
- License consequence: none; no code or dependency is taken here.

### Confirmation

Tests named in the lanes: `the_camera_is_closed_when_the_last_reader_leaves`,
`wake_sends_neutral_until_the_first_new_frame`,
`an_unreadable_camera_state_is_unknown`,
`login_start_follows_the_driver_install_state`; the phase 3 checklist
measures release time and the renegotiation gap in each application.

## Pros and Cons of the Options

- **(a) Driver launches the host.** akvirtualcamera's filter starts its
  broker service from inside the reading process. Bad: a camera driver that
  starts programs inside Zoom or a browser; no route on macOS.
- **(b) Signal a running host.** Microsoft's virtual camera sample signals
  a tray application over a pipe and does not launch it. This is (c) plus
  a signal, which the reader count already is.
- **(c) Resident host.** NVIDIA Broadcast stays resident and sleeps after
  30 s without readers; OBS launches nothing from its drivers.
- **(i) at once / (ii) grace.** WirePlumber suspends an idle camera node
  after 5 s; NVIDIA Broadcast after 30 s. Garim's criterion is one second
  (ADR-0008), and the camera light staying on after a call is what users
  notice, so it starts with no grace and measures.

## More Information

- Placeholder when the host is away: OBS on macOS and Windows keep a
  picture in the driver; Unity Capture lets the user choose it;
  v4l2loopback shows black unless a timeout image is set; a Media
  Foundation virtual camera persists only with system lifetime.
- Monitor: OverSight reads the Core Media I/O "running somewhere" property
  and notes false "on" readings on Apple silicon; Hammerspoon listens on
  the same property and the device list; `IMFSensorActivityMonitor`;
  i3status-rs. Wake: gaze gates its camera on logind's `PrepareForSleep`;
  no virtual camera read handles wake explicitly. Login: CropCam registers
  `SMAppService` as a toggle separate from installing its extension; no
  project read ties the two, which is Garim's own rule.
- Sources and line references: `research_notes/` (camera in use; virtual
  camera capture) and the research report of 2026-11-30 in pull request
  #26. Not researched: starting a host by systemd or D-Bus activation on
  Linux (B3). Relates to ADR-0004, ADR-0008, ADR-0011.
