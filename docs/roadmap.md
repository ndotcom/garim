# Development roadmap

Status: revised on 2026-11-29 after two red-team reviews (section 7); a
re-check of the revision is still open.

The order in which Garim is built, what runs in parallel, and what each
phase must prove before the next one starts. Every task still goes through
the six stages of `.claude/rules/workflow.md`; this document fixes only the
order between tasks. Product behaviour is in `docs/ui-spec.md`,
architecture in `reports/` section 10 and the ADRs.

## 1. Where the work runs

Development runs in a Claude Code session on the maintainer's Mac.

| Place | What it is | What it can prove | What it cannot |
| --- | --- | --- | --- |
| The Mac | Apple Silicon, macOS native, real camera | Everything on macOS, including the camera extension | The x86 performance target |
| Windows guest | Windows 11 on ARM in a VM on the Mac | Builds for x86, x64 and ARM64; driver registration; native ARM64 meeting apps and browsers; x64 apps under emulation | GPU execution providers; timing; native x64 behaviour |
| Linux guest | aarch64 Linux in a VM on the Mac | Build; `v4l2loopback` loaded as a kernel module; Firefox and Chromium | Zoom (its Linux client is x86-64 only); GPU; timing |
| CI | GitHub Actions: Ubuntu, macOS, Windows x64, Windows 11 ARM | fmt, clippy, tests, `cargo deny`; driver registration, enumeration and a test graph that pulls frames; release builds | Meeting apps; camera permission prompts; performance budgets |
| Reference laptop | A physical x86 laptop from about 2018, if the maintainer has one | The target "720p at 30 frames per second on a 2018-class laptop CPU"; native x64 Windows or Linux with Zoom | — |

Decisions:

- **macOS is the first complete platform.**
- **Hypervisor: UTM** (free, open source, one tool for both guests). The
  session on the Mac installs it and both guests itself. If a guest cannot
  draw the app window or cannot be given a camera (task 0.1), switch that
  guest to VMware Fusion and record why.
- **Guests prove that code works, not how fast it runs.** Performance is
  measured on the Mac as a proxy and signed off on the reference laptop.
  CI benchmarks are trend reports and never gate a merge.
- **Windows gets a third driver DLL for ARM64** next to x86 and x64, built
  and tested from phase 0. Native ARM64 Zoom, Teams, Chrome and Edge load
  only an ARM64 in-process filter, so without it the guest could not test
  them. Whether ARM64 is announced as supported is decided in phase 5.
- **Without a reference laptop the performance target stays unverified**
  and no release text may claim it.

## 2. Order at a glance

```
Phase 0  foundation ─┬─ Lane A  crates, five tracks ─┬─ Phase 2  the loop on macOS ─┬─ Phase 4  quality ── Phase 5  release
                     └─ Lane B  drivers, three tracks ┴──────────────────────────────┘  (drivers join the loop in phase 3)
```

Lanes A and B start together when phase 0 closes. Up to eight tracks may
run at once: workers run in the background, so the limit is not their
number but the gates in section 5.

## 3. Phases

### Phase 0. Foundation

Tasks on the same line run in parallel; lines run in order.

1. **0.1 Machines** ‖ **0.2 Signing set-up** ‖ **0.3 First ADRs**
2. **0.4 Workspace and CI**
3. **0.5 Shared types** ‖ **0.6 Inputs that agents may not fetch**
4. **0.7 Spikes** (four in parallel)
5. **0.8 Second ADRs**

- **0.1 Machines.** Rust and Xcode on the Mac; UTM with a Windows 11 ARM
  guest (MSVC with x86, x64 and ARM64 targets, CMake) and an aarch64 Linux
  guest. Check in each guest: an egui window draws; a camera is reachable
  (shared, or an external USB webcam passed through) and at what size and
  rate; on Linux, `v4l2loopback` builds and loads.
- **0.2 Signing set-up.** These have lead time, so they start on day one:
  Apple team ID, App Group, provisioning profiles for the app and the
  extension with the system-extension entitlement (Apple Development for
  daily work, Developer ID for release), notarisation credentials; the
  Windows signing route (SignPath Foundation application or a cloud-HSM
  certificate). `.claude/rules/swift-cmio.md` forbids agents from running
  `codesign`, `systemextensionsctl` and notarisation tools, so the
  maintainer runs those steps unless the maintainer changes that rule.
- **0.3 First ADRs**, approved before code depends on them: the dependency
  set (including `cbindgen`); the models and the "MediaPipe-only build"
  question that decides whether YuNet is bundled; a `garim-capture` crate
  for camera capture and pixel-format conversion, which no existing crate
  owns; the ARM64 Windows DLL; macOS build architectures; emoji and mask
  artwork sources; fuzzing (`cargo fuzz` needs nightly, which `CLAUDE.md`
  rules out: proposed as a crate outside the workspace with its own
  toolchain file, run only in CI); the performance reference machine.
- **0.4 Workspace and CI.** The crates exist and each declares the
  dependencies it will really use, so `Cargo.lock` and `cargo deny` check
  real dependencies and later tracks do not fight over the lock file. CI
  green on four runner types.
- **0.5 Shared types**, frozen at the end of this task: `Frame`, `Mask`,
  `FacePose`, `CoverRegion`, pixel formats and strides as fields, the stage
  error enum, the policy output enum, `FaceLostSetting`, and
  `PersonSignal { Present, Absent, Unknown }`. A trait goes into
  `garim-core` only when it has two implementations, the real one and the
  fake used in tests. After the freeze `garim-core`'s types change only
  through a serial task.
- **0.6 Inputs that agents may not fetch.** `licensing.md` and the project
  settings stop a session from downloading weights or editing `models/`.
  The maintainer adds the YuNet weights with their `MANIFEST.toml` entry,
  and a pinned ONNX Runtime library is provisioned on the Mac, in both
  guests and in CI (downloaded by a CI step with a checksum, never from
  `build.rs`). Also here: the generator for synthetic test sequences with
  ground-truth face boxes, which later serves as the oracle.
- **0.7 Spikes.** Thin end-to-end slices that carry a synthetic frame, never
  camera video. They are code, so each goes through the six stages, kept
  short.
  - S1 macOS: a signed, notarised, approved minimal camera extension whose
    frame a remote meeting participant sees.
  - S2 Windows guest: a minimal DirectShow filter, ARM64 and x64, seen in a
    browser and in Zoom.
  - S3 Linux guest: a `v4l2loopback` device fed from Rust, seen in Firefox
    and Chromium.
  - S4 Inference: `ort` loads YuNet and runs one inference on the Mac, in
    both guests and on CI; `tract` does the same.
- **0.8 Second ADRs**, written from what the spikes showed: the host and
  driver transport per system (the macOS host pushes sample buffers into
  the extension's sink, so one shared ring format may be the wrong
  abstraction); where the Linux backend and its helper live; behaviour
  requirements 1 to 5 and 8 of `docs/ui-spec.md` section 10. Items 6 and 7
  wait for phase 3, and the window frame ADR is written with the window
  code.

Exit: build, lint, tests and `cargo deny` pass on CI with real
dependencies; the shared types have closed a design red team; the four
spikes work; signing works on the Mac; every ADR above is accepted.

### Lane A. One crate each (five tracks)

Each track owns one crate, depends only on the frozen types, and is tested
on synthetic frames.

- **A1 `garim-core`**: the cover-policy state machine with time passed in;
  property tests; the allocation-counting harness; `BUDGETS.md` with
  numbers. Required test: `unknown_person_signal_never_reaches_no_person`.
- **A2 `garim-vision`**: YuNet through `ort` with the `tract` fallback, box
  decoding and NMS, the tracker with a time-based lost-track buffer. Tests
  here: model returns nothing; model returns an error. Timeouts and panics
  belong to the threads and are tested in phase 2.
- **A3 `garim-render`**: the covers, including a **2D mask** placed from
  YuNet's five landmarks so that the default mode 마스크 works before the
  3D mask exists; blur, mosaic, emoji; the full-frame substitutes. Golden
  tests, and for each cover the two mandatory tests of
  `privacy-invariants.md`.
- **A4 `garim-app`**: the egui shell on a fake pipeline: every surface in
  `docs/ui-spec.md` including Help, theme from `design/tokens.json`,
  Pretendard, settings persistence, a pseudo-locale in CI. This track is
  the only one that edits `i18n/`; others ask it for strings.
- **A5 `garim-vcam` and `garim-capture`**: the `VirtualCamera` and
  `CameraUsageMonitor` traits, the transport codecs with fuzz targets, fake
  backends, and capture behind a trait with pixel-format conversion.

Exit for each track: its three red teams closed; `privacy-reviewer` for
core, vision, render and vcam; `license-auditor` for artwork, fonts and
models; the orchestrator's own `/check`.

### Lane B. Drivers (three tracks, alongside lane A)

The spikes grow into the real drivers. Until phase 3 a driver is fed
synthetic frames only.

- **B1 macOS**: the Swift camera extension; `xcodebuild` job in CI.
- **B2 Windows**: the C++ DirectShow filter for x86, x64 and ARM64; CMake
  job in CI with registration, enumeration and a frame-pulling test graph.
- **B3 Linux**: the `v4l2loopback` backend; PipeWire afterwards.

Every driver must pass, as tests: the "Garim is not running" frame; a
placeholder when frames stop arriving, never a stale real frame; a
placeholder while the host warms up and after wake from sleep.

### Phase 2. The loop on macOS (serial)

Camera to preview: capture, the three threads, detection, tracking, policy,
cover, preview in the app window.

- No segmentation exists yet, so the person signal is `Unknown` and a lost
  face ends in `FaceNotFound`, never in `NoPerson`.
- Each of these inputs has a test that ends in the neutral frame: camera
  unplugged, device switched, resolution changed, model fails to load, the
  ONNX Runtime library is missing, inference times out, inference panics,
  wake from sleep.
- The synthetic sequences (hand over face, profile, leaving, two people,
  low light) are checked against their ground-truth boxes: no output frame
  leaves a face box uncovered.

Exit: the tests above pass; the budgets in `BUDGETS.md` are met on the Mac;
the result on the reference laptop is recorded, or the gap is.

### Phase 3. Garim Camera in real meetings

The loop's output goes into the drivers; the wake and sleep state machine,
the normal-camera monitor and notice card, the tray menu and start at login
are wired in.

Exit, where "works" means **the other participant receives covered
frames**:

| System | Checked with |
| --- | --- |
| macOS | Zoom, Teams, Google Meet in Chrome and in Safari |
| Windows guest, ARM64 DLL | native ARM64 Zoom, Teams, Chrome, Edge |
| Windows guest, x64 DLL | x64 builds of Zoom and Chrome installed on purpose; CI test graph on the x64 runner |
| Windows, x86 DLL | a 32-bit test graph |
| Linux guest | Firefox and Chromium with Google Meet and Teams on the web |

Also at exit: the camera is released within one second after the last
consumer leaves; idle CPU stays under one percent of one core. Zoom on
Linux and native x64 Windows are checked on the reference laptop, or
recorded as untested.

### Phase 4. Quality (parallel)

- **4A Segmentation**: Selfie Segmenter gives a real `PersonSignal`, which
  enables `NoPerson`; background blur and replacement; the picker wired to
  real output.
- **4B Landmarks and the 3D mask**: Face Landmarker, pose solver, mask
  mesh and its artwork, shading, colour matching.
- **4C Performance** on the reference laptop.
- **4D Windows Media Foundation backend**, if phase 3 shows it is needed.

Each feature in 4A and 4B names its "model returns nothing" and "model
errors or times out" tests.

### Phase 5. Release

Signing in CI and notarisation, installers, the opt-in update check with
minisign, translation and accessibility pass, help pages, the privacy
notice and the note about exam software, app icon exports, the third-party
licence bundle, release notes.

## 4. What the maintainer sees

1. Phase 0: a test picture from Garim Camera in a real meeting on macOS,
   and in both guests.
2. Lane A: the app window with every screen working on fake video.
3. Phase 2: the maintainer's own camera, face covered, in the preview.
4. Phase 3: a real meeting through Garim Camera, macOS first.
5. Phase 4: the 3D mask and backgrounds.
6. Phase 5: signed releases.

## 5. Rules for parallel work

- One worker owns one crate or one platform directory, in its own
  worktree.
- A stage starts only when the red team before it has closed: plan, red
  team, design, red team, implement, red team. A track waiting on a red
  team does not hold the others.
- The frozen types, `Cargo.toml` dependencies and `i18n/` each have one
  owner; a track that needs a change there stops and reports it.
- A track whose input is missing (weights, an ADR, a signing step) waits;
  the others go on.

## 6. What the maintainer supplies

1. Whether a physical x86 laptop from about 2018 is available.
2. The Apple signing items of task 0.2, and whether agents may run the
   signing commands on the Mac (a change to `swift-cmio.md`).
3. The model weights of task 0.6, or permission for one named task to add
   them.
4. The Windows signing route.
5. Approval of each ADR in 0.3 and 0.8.

## 7. Red-team record

Two red teams attacked the first draft: one on order, invariants and rule
collisions, one on the Mac and virtual-machine environment.

| Finding | Severity | What was done |
| --- | --- | --- |
| The person signal was untyped, so a missing segmenter could be read as "nobody there" and pass the raw frame | blocker | `PersonSignal` with `Unknown` in 0.5; required test in A1 |
| The detection track needed weights and a runtime library nobody may fetch | blocker | Task 0.6 with a human owner; A2 runs on `tract` or a fake until then |
| Signing was scheduled after the phase that needs it | blocker | Task 0.2 and spike S1 in phase 0 |
| Nothing could measure the 2018-laptop target | blocker | Reference laptop row; CI benches are trends only; no claim without it |
| A Windows guest on ARM cannot load x86 or x64 filters into native ARM64 apps | blocker | ARM64 DLL from phase 0; exit table names the architecture per check |
| Drivers, transport and runtime loading were first tried late; the IPC ADR came before any driver | warning | Spikes in 0.7; transport ADR after them in 0.8; drivers run as lane B |
| Driver safety had no exit test | warning | Three placeholder tests in lane B; platform jobs in CI |
| Phase 3 exits could not be met in the guests; "can be chosen" proved little | warning | Exit table with named builds; "the other participant receives covered frames" |
| `garim-core` had no stable owner; speculative traits | warning | Types frozen after 0.5; two-implementation rule |
| Unused workspace dependencies never reach the lock file | warning | Crates declare real dependencies in 0.4 |
| The default mode 마스크 had no implementation until phase 4 | warning | 2D mask in A3; artwork decision in 0.3 |
| Timeout and panic tests could not be proved in the vision crate; fuzzing needs nightly | warning | Moved to phase 2; fuzzing ADR in 0.3 |
| Exit criteria without an oracle or a number | warning | Ground-truth sequences in 0.6; error inputs listed; numeric limits |
| Reviewers missing from exits; no owner for capture and the pipeline | warning | Reviewers named in lane A's exit; `garim-capture` ADR |
| Five tracks at once is too many for one orchestrator | warning | Not reduced: workers run in the background, so the cost is review load, not waiting. The gates in section 5 are stated instead |
| Zoom has no aarch64 Linux client | warning | Linux guest row says browsers only; Zoom on the reference laptop |
| Camera sharing into a guest is unproven | warning | Checked in 0.1 with a USB webcam as fallback |
| The macOS extension loop is slow and needs hands | warning | 0.2 and S1 first; rule change listed in section 6 |
| GPU execution providers do not run in guests | warning | Stated in section 1 |
| Windows signing from a VM | warning | Signing in CI; route chosen in 0.2 |
| Window ADR timing, MediaPipe-only build, Help, pseudo-locale, privacy notice, Media Foundation, Linux helper location, `i18n/` ownership | notes | Each placed in the task named above |
