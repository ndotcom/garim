---
status: "accepted"
date: 2026-12-02
decision-makers: [maintainer]
consulted: []
informed: []
---

# Where no virtual camera is being fed, the loop still composes and previews

## Context and Problem Statement

The window shows a live, covered picture in its "Garim Camera missing"
row (`docs/ui-spec.md` section 4), and the maintainer decided on
2026-12-02 that the loop composes and previews where no virtual camera
exists. Today the output thread waits for the transport's start before it
composes anything, and Windows and Linux have no driver transport until
those of ADR-0021 and ADR-0022 are built. So on a Mac whose extension is
not approved, and on Windows and Linux altogether, the window has no
picture.

## Decision Drivers

- Nothing leaves the process while no driver is fed, and the window never
  shows a covering state as if it were being sent (`privacy-invariants.md`).
- One code path for the loop on every system (`engineering.md`).
- No retry rule that nobody has measured.

## Considered Options

1. The loop composes from its first frame whether or not the transport
   feeds a driver; each system has one transport under one name, and
   where a system has no driver transport yet, one that hands nothing on.
2. No loop without a driver: the window shows only "setup needed".
3. The app holds an optional transport and a second loop without one.

## Decision Outcome

Chosen option: 1.

1. **The output thread composes, previews and updates its status from
   the first frame**, whether or not the transport feeds a driver. A
   frame counts as published only when it was handed to a driver.
2. **`garim-vcam` exports one transport per system as `SystemCamera`,
   made by `system_camera(size)`.** On macOS it is the sink transport of
   ADR-0011. Where a system has no driver transport yet (Windows until
   ADR-0021's is built, Linux until ADR-0022's), it is a transport with
   no driver: it runs the composing step and hands nothing on. It says
   that the driver is absent and that no application reads.
3. **Two session values tell the window what is true.** "Not started":
   no start of the transport has returned yet. "Not feeding": no frame is
   handed to a driver (a start is being tried, a try failed for a reason
   other than an absent device, or the transport was stopped). An absent
   device keeps its own value. While one of the three holds, the window
   does not show "face covered". After a start succeeds, the first frame
   handed to the driver is a neutral one (ADR-0004).
4. **While Garim Camera is not being fed, the loop tries the transport's
   start once per pass**, which is the cadence it had while waiting to
   start; what is new is that it composes and previews meanwhile, and
   that it tries again after a device it fed has gone. UnityCapture's
   sender likewise checks on every frame sent, with no timer
   (`shared.inl` L63-66, `UnityCapturePlugin.cpp` L78 at 3ed54c3). OBS
   fails its virtual camera's start once and waits, but its start is the
   user's button (`plugins/mac-virtualcam/src/obs-plugin/plugin-main.mm`
   L301-317 at 6b658101); Garim's is automatic, so it does not follow
   that. Measured on 2026-12-02 (one Mac, debug build, a test thread,
   three runs of 200 calls after the process's first Core Media I/O
   call): with the device absent a try took a median of 1.1 to 1.6
   microseconds and at most 31; the first Core Media I/O call of a
   process took 57 to 174 ms, once; a start that succeeds took a median
   of 2.3 to 2.8 ms and at most 33.6. These costs now fall on the thread
   that composes. A try against a device that is listed but whose stream will not
   start took a median of 12.9 to 13.9 microseconds and at most 164
   (three runs of 200 at a load of 8 to 9; the real queue copy, the real
   listeners and the real tear-down, no stream started; measured when it
   was built, pull request #152). Each such try leaves one backstop
   block that lives 5 s: about 150 alive at 30 tries a second, all freed.
   **This shows cost only.** Whether a try sees an extension that was
   approved while Garim runs is not measured; until it is, the user may
   have to show the window again or start Garim again after approving.
   A later change replaces the try per pass with the system's device
   events or a check of one device, after that measurement.
5. **`garim-app` gains the module `source`**: the real loop source, which
   composes capture, detector, cover and `SystemCamera` into the loop. Its
   items are public for the crate's integration tests only.

### Consequences

- Good, because the window previews on every system before any driver
  exists, and "camera to preview" does not wait for the drivers.
- Good, because nothing new can leave the process: a transport that is
  not feeding hands nothing on, and the preview takes only the policy's
  output.
- Bad, because on Windows and Linux the window says "Garim Camera
  missing" with nothing the user can set up until the drivers land; the
  row offers no action, so it promises none.
- Bad, because a device lookup per pass allocates while the device is
  absent, on a thread that otherwise does not; `garim-vcam` and
  `garim-app` are outside the hot-path rule, and it is written down
  rather than left unsaid.
- The physical camera runs while the window is shown even when no
  virtual camera exists; that was decided with the preview (2026-12-02).

### Confirmation

Tests: the transport with no driver runs the composing step once and
feeds nothing; every session and reader value a start can write, with a
covered picture composed, gives a row that is not "face covered"; nothing
is published while not feeding; the first frame after a start is neutral;
the two failure-mode tests of `privacy-invariants.md` through the loop
while not feeding. `privacy-reviewer` reviews the change.

## Pros and Cons of the Options

### 2. No loop without a driver

- Good, because nothing changes.
- Bad, because it breaks the row ui-spec section 4 describes and leaves
  Windows and Linux with no preview until their drivers exist.

### 3. An optional transport in the app

- Bad, because the transport trait is sealed and the loop is generic
  over it: a second loop would be a second code path for the cover
  policy to be right in.

## More Information

Relates to ADR-0004, ADR-0011, ADR-0012, ADR-0021, ADR-0022. Rejected
along the way: a retry timer of Garim's own (no project read retries a
virtual camera's start on a timer).
