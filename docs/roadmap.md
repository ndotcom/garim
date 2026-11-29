# Development roadmap

Status: draft, under red-team review.

The order in which Garim is built, what runs in parallel, and what each
phase must prove before the next one starts. Every task inside a phase
still goes through the six stages of `.claude/rules/workflow.md`; this
document only fixes the order between tasks. Product behaviour is in
`docs/ui-spec.md`, architecture in `reports/` section 10 and the ADRs.

## 1. Where the work runs

| Place | What it is | What it can prove |
| --- | --- | --- |
| Maintainer's Mac | The primary machine. macOS is built and run natively, with a real camera | Everything on macOS, including the camera extension |
| Windows VM on that Mac | Windows guest under a hypervisor | Windows build, driver registration, meeting apps |
| Linux VM on that Mac | Linux guest under a hypervisor | Linux build, `v4l2loopback` (a VM can load kernel modules), meeting apps |
| Cloud session | Linux container, no camera, no GPU, no kernel modules | Phases 0 and 1, anything tested on synthetic frames |
| CI | GitHub Actions on Ubuntu, macOS and Windows runners | fmt, clippy, tests, `cargo deny` on all three; release builds |

Assumptions to confirm:

- The Mac is Apple Silicon, so both guests are ARM64 (Windows 11 on ARM,
  aarch64 Linux). x64 Windows programs then run under emulation in the
  guest, and the x64 Windows build is exercised natively only in CI.
- The hypervisor shares the Mac's camera with a guest, or passes a USB
  camera through. Frame timing inside a guest is not representative, so
  performance budgets are measured on macOS natively and on CI runners.

Consequence: **macOS is the first complete platform.** Windows and Linux
follow in the VMs.

## 2. Phases

### Phase 0. Foundation (serial)

Everything later edits the same manifest and shares the same types, so
this phase is not split.

- 0.1 Cargo workspace with the five empty crates, lints, `deny.toml`
  wiring, SPDX headers, CI green on three operating systems.
- 0.2 `garim-core` shared types and errors: `Frame`, `Mask`, `FacePose`,
  `CoverRegion`, pixel formats and strides as fields, the stage error enum.
  The traits the other crates implement (`FaceDetector`, `Renderer` and so
  on) live here so no crate depends on a sibling.
- 0.3 ADRs, approved by the maintainer before any code depends on them:
  - the dependency set, added once to `[workspace.dependencies]` so later
    parallel tasks do not fight over `Cargo.lock` (`ort`, `tract`, `nokhwa`,
    `egui`/`eframe`, `fluent`, `tray-icon`, `thiserror`, `anyhow`,
    `tracing`, `proptest`, `insta`, `criterion`);
  - the three models (YuNet, MediaPipe Face Landmarker, MediaPipe Selfie
    Segmenter) and how weights enter `models/`, which the project settings
    protect from edits;
  - host and driver IPC format v1;
  - the eight behaviour requirements in `docs/ui-spec.md` section 10 and
    the window frame items in section 4.3.

Exit: `cargo build`, `cargo lint`, `cargo nextest run`, `cargo deny check`
pass on the three CI systems with empty crates; the shared types have been
through a design red team.

### Phase 1. One crate each (five tracks in parallel)

Each track owns one crate and is tested on synthetic frames only; no camera
is needed. A track depends on `garim-core` types and on nothing else.

- 1A `garim-core`: the cover-policy state machine (`Covered`, `Holding`,
  `FaceNotFound`, `NoPerson`, `Neutral`) with time passed in, property
  tests, the allocation-counting harness, `BUDGETS.md`.
- 1B `garim-vision`: YuNet through `ort` with the `tract` fallback, box
  decoding and NMS, the tracker with a time-based lost-track buffer. Tests
  include "model returns nothing" and "model errors or times out".
- 1C `garim-render`: the 2D covers (solid, blur, mosaic, emoji) and the
  full-frame substitutes (strong blur, solid, neutral frame), with golden
  tests. The 3D mask is phase 4.
- 1D `garim-app`: the egui shell. Theme from `design/tokens.json`,
  Pretendard, every screen in `docs/ui-spec.md` (main window, settings,
  first run, about, background picker) driven by a fake pipeline. Fluent
  with `en` and `ko`. Settings persistence.
- 1E `garim-vcam`: the `VirtualCamera` and `CameraUsageMonitor` traits, the
  IPC ring header codec with a fuzz target, a fake backend for tests.

Exit: each crate's tests pass on CI; each crate has closed its three red
teams.

### Phase 2. The loop on macOS (serial)

Real camera to preview on the Mac: capture (`nokhwa`, AVFoundation), the
three threads (capture, inference, compose), detection, tracking, policy,
2D cover, preview in the app window.

- Until segmentation exists (phase 4) the pipeline has no person signal, so
  a lost face always ends in `FaceNotFound` and never in `NoPerson`.
- Integration tests feed recorded synthetic sequences (hand over face,
  profile, leaving, two people, low light) and assert that no output frame
  shows an uncovered face.
- Criterion benches for each stage against `BUDGETS.md`.

Exit: 720p at 30 frames per second on the Mac, zero uncovered frames on the
adversarial set, every error path shown to end in `Neutral`.

### Phase 3. Virtual camera (three tracks in parallel, plus a shared one)

- 3M macOS: Swift CMIO Camera Extension, host sink, wake on `startStream`.
- 3W Windows: C++ DirectShow source filter (x86 and x64), shared-memory
  queue, wake events.
- 3L Linux: `v4l2loopback` helper; PipeWire afterwards.
- 3X Shared, in `garim-vcam` and `garim-app`: the wake and sleep state
  machine, the normal-camera monitor and notice card, tray menu, start at
  login, the driver's "not running" frame.

Exit: Garim Camera can be chosen in Zoom, Google Meet, Teams and a browser
on each system; idle CPU near zero; the camera is released when the last
consumer leaves.

### Phase 4. Quality (parallel)

- 4A Segmentation: Selfie Segmenter, the `NoPerson` state, background blur
  and replacement, the background picker wired to real output.
- 4B Landmarks and the 3D mask: Face Landmarker, pose solver, mask mesh,
  shading, colour matching.
- 4C Performance pass against the budgets on a 2018-class laptop.

### Phase 5. Release

Signing and notarisation, installers, the opt-in update check with
minisign, translation and accessibility pass, help pages, app icon
exports, the third-party licence bundle, release notes.

## 3. Rules for parallel work

- One worker owns one crate or one platform directory; each works in its
  own worktree.
- Dependencies are added only in phase 0 or by a serial task; a parallel
  track that needs a new one stops and reports it.
- The orchestrator writes the plan and the design for all tracks of a phase
  before the first worker starts, so the tracks agree on the shared types.
- Three to five tracks at a time; more than that and the red teams become
  the bottleneck.

## 4. What the maintainer sees

1. After phase 1: the app window opens and every screen works on fake
   video.
2. After phase 2: the maintainer's own camera, face covered, in the
   preview.
3. After phase 3: Garim Camera selected in a real meeting, first on macOS.
4. After phase 4: the 3D mask and backgrounds.
5. After phase 5: signed releases for three systems.

## 5. Open decisions

- Apple Silicon or Intel Mac; which hypervisor; how the guests get a
  camera.
- Whether Windows on ARM is a supported target (an ARM64 driver DLL next
  to x86 and x64) or only a development convenience.
- How model weights are added to `models/`.
- Whether the deferred side work (blotch-removal skill, app icon exports)
  waits for phase 5.
