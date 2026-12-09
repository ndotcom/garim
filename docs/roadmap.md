# Development roadmap

Status: decided on 2026-11-29 after five red-team reviews (section 8).

The order in which Garim is built, what runs in parallel, and what each
phase must prove before the next one starts. Every task still goes through
the six stages of `.claude/rules/workflow.md`; this document fixes only the
order between tasks. Product behaviour is in `docs/ui-spec.md`,
architecture in `reports/` section 10 and the ADRs.

## 1. Where the work runs

Development runs in a Claude Code session on the maintainer's Mac. That
session installs the tools, the hypervisor and both guests itself.

| Place | What it is | What it can prove | What it cannot |
| --- | --- | --- | --- |
| The Mac | Apple Silicon, macOS native, real camera | Everything on macOS, including the camera extension | The x86 performance target |
| Windows guest | Windows 11 on ARM | Builds for x86, x64 and ARM64; driver registration; native ARM64 meeting apps and browsers; x64 apps under emulation | GPU execution providers; timing; native x64 behaviour |
| Linux guest | aarch64 Linux | Build; `v4l2loopback` as a kernel module; Firefox and Chromium | Zoom (its Linux client is x86-64 only); GPU; timing |
| CI | GitHub Actions: Ubuntu, macOS, Windows x64, Windows 11 ARM | fmt, clippy, tests, `cargo deny`; driver registration, enumeration and a test graph that pulls frames; instruction counts for the hot path | Meeting apps; camera permission prompts; wall-clock budgets |
| Reference laptop | The maintainer's x86 laptop from about 2018; low priority, used late | The target "720p at 30 frames per second on a 2018-class laptop CPU" for Windows and Linux (on macOS the reference machine is the development Mac, an Apple M1: maintainer, 2026-12-04); native x64 Windows or Linux with Zoom | — |

Decisions; the hard calls among them cite precedents in section 7:

- **macOS is the first complete platform**, because it is the machine the
  maintainer works on. This is a constraint, not a choice.
- **Hypervisor: VMware Fusion.** It is free, gives a Windows 11 ARM guest
  DirectX 11 and an ARM Linux guest OpenGL, and passes a USB camera
  through. UTM's Windows graphics driver is experimental and its USB
  passthrough on Apple Silicon is reported broken. If task 0.1 shows a
  guest cannot draw the window or get a camera, try Parallels (paid, shares
  the Mac's camera) for that guest and record why.
- **Guests prove that code works, not how fast it runs.** Wall-clock
  budgets in `BUDGETS.md` have two columns: a Mac figure, measured on a
  quiet machine with no other track building and used as the gate until
  the laptop is available, and the reference-laptop figure that signs the
  target off. CI gates only on instruction counts.
- **Until the reference laptop has been used, the performance target is
  unverified** and no release text may claim it.
- **Windows ships three filter binaries: x86, x64, and Arm64X.** The
  installer registers the x86 one on every system for 32-bit apps, the x64
  one on Intel and AMD systems, and the Arm64X one on Windows on ARM, where it serves native ARM64 apps and emulated x64
  apps under one registration. A plain ARM64 DLL next to an x64 one would
  fight over that registration, as OBS's does; an Arm64X binary is not
  expected to load on an Intel or AMD system (not documented; the x64
  runner records what happens). ADR-0009 sets what track B2's spike must
  settle before the filter is written.

## 2. Order at a glance

```
Phase 0  foundation ── Phase 1 ─┬─ lane A  crates, six tracks  ─┬─ Phase 2  the loop on macOS ── Phase 3  real meetings ── Phase 4  quality ── Phase 5  release
                                └─ lane B  drivers, three tracks ┘
```

Lanes A and B start together when phase 0 closes. Up to nine tracks may
run at once: workers run in the background, so the limit is the gates in
section 5, not the number of workers.

## 3. Phases

### Phase 0. Foundation

Tasks on the same line run in parallel; lines run in order.

1. **0.1 Machines** ‖ **0.2 Apple signing** ‖ **0.3 First ADRs**
2. **0.4 Workspace and CI**
3. **0.5 Shared types, draft** ‖ **0.6 Model and runtime in place**
4. **0.7 Spikes** (three in parallel)
5. **0.8 Second ADRs**, then the shared types are frozen

- **0.1 Machines.** Rust and Xcode on the Mac; VMware Fusion; a Windows 11
  ARM guest with MSVC (x86, x64, ARM64 and ARM64EC targets) and CMake; an aarch64 Linux
  desktop guest. Checked in each guest: an egui window draws; a camera is
  reachable and at what size and rate; on Linux, `v4l2loopback` builds and
  loads. On the Mac, the size and rate of the built-in camera and of a USB
  webcam are measured with the system's own tool (ADR-0008).
- **0.2 Apple signing.** Team ID, App Group, provisioning profiles for the
  app and the extension with the system-extension entitlement as
  `swift-cmio.md` requires, notarisation credentials in the keychain.
  Whether daily builds can use a development profile is settled in spike
  S1's plan, with precedent. The session runs the tools; the steps only a
  person can do are in section 6.
- **0.3 First ADRs**, accepted before code depends on them. Done on
  2026-11-29 as ADR-0006 (detector), ADR-0007 (dependencies, ONNX Runtime,
  instruction counts, who adds a dependency), ADR-0008 (`garim-capture`)
  and ADR-0009 (Windows binaries, macOS architecture). They answered:
  - the "MediaPipe-only build" question first, because it decides whether
    YuNet exists in the default build and so shapes A2, A3 and spike S2;
  - the dependency set (`cbindgen` moved to B2's transport ADR), the
    instruction-count benchmark tool, and how the ONNX Runtime library reaches development
    machines and CI. The ADR chooses the way with precedent; `rust.md`
    already rules out network access from `build.rs`;
  - the models;
  - a `garim-capture` crate for camera capture and pixel-format conversion,
    which no existing crate owns. The report already chose `nokhwa` over
    per-system capture code (`reports/`, section 4, with its comparison
    table); the crate contains no `cfg(target_os)`, and anything specific
    to one system stays behind a trait in `garim-vcam`;
  - the Windows filter binaries (x86, x64, Arm64X) and macOS build
    architectures;
  - that a worker may add a dependency or a model this ADR names, when its
    brief says so (an amendment to `orchestration.md`, section 6).
- **0.4 Workspace and CI.** The crates exist and each declares the
  dependencies the ADR approved for it, so `Cargo.lock` and `cargo deny`
  check real dependencies. A dependency added later is a serial task, and
  a change to `deny.toml` needs the maintainer's approval first.
- **0.5 Shared types, draft**: `Frame`, `Mask`, `FacePose`, `CoverRegion`,
  pixel formats and strides as fields, the stage error enum, the policy
  output enum, `FaceLostSetting`, `PersonSignal { Present, Absent,
  Unknown }`, and `OutputFrame`, the only type a transport accepts.
  `garim-core` builds an `OutputFrame` in one place: after the cover trait
  it defines (implemented in `garim-render`, with a fake for tests) has
  returned `Ok` into an output buffer that is not the input, or from the
  neutral frame otherwise. There is no public constructor and no
  test-support one, except `OutputFrame::neutral`, which can only produce
  the neutral frame. `Mask` and `FacePose` are not in the draft; they are
  added at the start of 4A and 4B, where their first users are (both
  agreed by the maintainer on 2026-11-30). A trait goes into `garim-core` only when it has two
  implementations, the real one and the fake used in tests.
- **0.6 Model and runtime in place.** The session adds both YuNet files
  (ADR-0006) under `licensing.md` (licence files, manifest entries, hashes,
  licence audit), and writes the fetch script that puts ONNX Runtime
  1.31.0 from NuGet, checked against a recorded hash, on the Mac, in both
  guests and in CI (ADR-0007).
- **0.7 Spikes.** Thin end-to-end slices carrying a synthetic frame, never
  camera video outside S3. Each is code and goes through the six stages, kept short.
  - S1 macOS: a signed, notarised, approved minimal camera extension whose
    frame applications show: a `getUserMedia` page in Chrome and in Safari,
    and QuickTime Player or Photo Booth, which are already on the Mac and
    need no account. Meeting applications, and what the other participant
    of a meeting receives, are checked in phase 3 with the real picture
    (changed by the maintainer on 2026-11-30: for a test picture the
    browser is enough).
  - S2 Inference: `ort` loads each YuNet file and runs one inference on the
    Mac, in both guests and on CI; `tract` does the same. The spike times
    them and keeps one file (ADR-0006), and records an ETW trace of ONNX
    Runtime on Windows, ARM64 and x64, to show no telemetry event is
    emitted (ADR-0007).
  - S3 Capture: nokhwa reads the Mac's built-in camera and a USB webcam,
    and a camera in each guest, recording size, format, frame count and
    timings only, with the pass criteria of ADR-0008.
- **0.8 Second ADRs**, from what the spikes showed: the macOS transport
  (the host pushes sample buffers into the extension's sink, so one shared
  ring format for every system may be the wrong abstraction; the ADR must
  require that the extension's sink accepts only the host's signing
  identifier and team, with no takeover by another process, that a frame's
  age is counted from when the host queued it, and it must settle how a
  camera frame's colour attachments reach a stream format that matches
  them, all of which spike S1 part 2 showed), and behaviour
  requirements 1 to 5 and 8 of `docs/ui-spec.md` section 10. The Windows
  and Linux transport ADRs are written at the start of B2 and B3 from
  their own spikes; items 6 and 7 of section 10 wait for phase 3; the
  window frame ADR is written with the window code.

Exit: build, lint, tests and `cargo deny` pass on CI with real
dependencies; all three spikes work; signing works on the Mac; the ADRs above
are accepted; the shared types have closed a design red team and are
frozen. After the freeze they change only through a serial task.

### Phase 1, lane A. One crate each (six tracks)

Each track owns one crate, depends only on the frozen types, and is tested
on synthetic frames.

- **A1 `garim-core`**: the cover-policy state machine with time passed in;
  property tests; the allocation-counting harness; `BUDGETS.md` with
  numbers; the generator of synthetic sequences with ground-truth face
  boxes (behind a test-support feature), which phase 2 uses as its oracle.
  The design defines "covered" for each cover mode (which part of the face
  box, and how strong a blur or mosaic counts), with precedent. This track
  owns `BUDGETS.md`; other tracks report their numbers to it. Required
  test: `unknown_person_signal_never_reaches_no_person`.
- **A2 `garim-vision`**: the detector through `ort` (the only runtime,
  ADR-0007), box decoding and NMS, the tracker with a time-based lost-track
  buffer. Tests here: model returns nothing; model returns an error.
  Timeouts and panics belong to the threads and are tested in phase 2.
- **A3 `garim-render`**: starts with an ADR on two things, each with
  precedent: where mask and emoji artwork comes from, and how the default
  mode 마스크 works before the 3D mask exists (a 2D mask placed from the
  detector's five landmarks, or falling back to 얼굴 전체 until 4B). Then
  the covers: mask, blur, mosaic, emoji; the full-frame substitutes. Golden tests,
  and for each cover the two mandatory tests of `privacy-invariants.md`.
- **A4 `garim-app`**: the egui shell on a fake pipeline: every surface in
  `docs/ui-spec.md` including Help, theme from `design/tokens.json`,
  Pretendard, settings persistence, a pseudo-locale in CI. Every row of
  the state table in `docs/ui-spec.md` section 4 has a test, including the
  warning shown while "그대로 보여주기" sends an uncovered picture. This
  track is the only one that edits `i18n/`; others ask it for strings.
- **A5 `garim-vcam`**: starts with the fuzzing ADR (a `fuzz/` crate in its
  own workspace while the product stays on stable, short runs on every
  pull request; the ADR chooses how that crate gets the nightly features
  `cargo fuzz` needs). The `VirtualCamera` and `CameraUsageMonitor` traits,
  fake backends and the macOS transport first. The Windows and Linux
  codecs, their fuzz targets and the generated C header that B2 reads
  follow the transport ADRs written at the starts of B2 and B3.
- **A6 `garim-capture`**: capture behind a trait, with a timeout reported
  as an error, in Garim's own backend per system (macOS first, ADR-0013;
  Windows and Linux, ADR-0016, which also settles the Motion-JPEG decoder
  and pixel conversion), then nokhwa and the spike's example leave.

### Phase 1, lane B. Drivers (three tracks)

A driver is fed synthetic frames only until phase 3.

- **B1 macOS**: the Swift camera extension grown from spike S1;
  `xcodebuild` job in CI.
- **B2 Windows**: starts with its own spike (a minimal filter seen in a
  browser and in Zoom, ARM64 and x64) and the transport ADR. Then the C++
  DirectShow filter; CMake job in CI with registration, enumeration and a
  frame-pulling test graph.
- **B3 Linux**: starts with its own spike (a `v4l2loopback` device fed from
  Rust, seen in Firefox and Chromium) and the ADR on transport and on where
  the backend and its helper live. PipeWire afterwards.

Every driver passes these as tests, each with a CI job: the "Garim is not
running" frame; a placeholder when frames stop arriving, never a stale real
frame (`v4l2loopback` keeps the last frame by itself, so B3's design must
say how it is replaced); a placeholder while the host warms up and after
wake from sleep; the host dying in the middle of a write; a consumer
connecting before the first processed frame; a format chosen by the
consumer.

Exit for every track in both lanes: its three red teams closed;
`privacy-reviewer` for core, vision, render, vcam, capture and the
drivers; `license-auditor` for artwork, fonts, models and any code copied
from OBS or elsewhere; the orchestrator's own `/check`.

### Phase 2. The loop on macOS (serial)

Camera to preview: capture, the three threads, detection, tracking, policy,
cover, preview in the app window.

- No segmentation exists yet, so the person signal is `Unknown` and a lost
  face ends in `FaceNotFound`, never in `NoPerson`.
- The host's start-up time is measured from the start request to its
  first processed frame; the drivers' start-up allowance (ADR-0012) is set
  from it.
- Each of these inputs has a test that ends in the neutral frame: camera
  unplugged, device switched, resolution changed, model fails to load, the
  ONNX Runtime cannot be initialised (library missing, or a telemetry
  switch not set), inference times
  out, inference panics, wake from sleep.
- The task that first calls `onnx_runtime` from the product binary
  (`main`; not `garim-app`'s library code or tests) sets
  `ORT_DISABLE_TELEMETRY` and `ORT_RUNNING_UNIT_TESTS` as the first action
  of `main` and carries the test ADR-0007 asks for (the built program run
  with an emptied environment). The call needs `unsafe`; `rust.md` allows
  it there as its one exception (approved 2026-11-30).
- Core dumps and error reports are switched off at start-up on each
  system, with precedent and a test (ADR-0008).
- The synthetic sequences (hand over face, profile, leaving, two people,
  low light) are checked against their ground-truth boxes with A1's
  definition of "covered", once for each `FaceLostSetting`: no output
  frame leaves a face box uncovered, except in `FaceNotFound` under
  "show as is", where the warning state must be reported instead.
- A compile-fail test shows that a transport accepts `OutputFrame` and
  nothing else.
- Real camera output is judged under "Development with a real camera" in
  `engineering.md`.

Exit: the tests above pass; `privacy-reviewer` has passed the wiring; the
Mac figures in `BUDGETS.md` are met.

### Phase 3. Garim Camera in real meetings

The loop's output goes into the drivers; the wake and sleep state machine,
the normal-camera monitor and notice card, the tray menu and the tray setting (ADR-0012)
are wired in.

Exit, where "works" means **the other participant receives covered
frames**:

| System | Checked with |
| --- | --- |
| macOS | Zoom, Teams, Google Meet in Chrome and in Safari |
| Windows guest, native ARM64 | Zoom, Teams, Chrome, Edge |
| Windows guest, x64 apps under emulation (Arm64X binary) | x64 builds of Zoom and Chrome installed on purpose |
| Windows, x64 binary | CI test graph on the x64 runner; meeting apps on the reference laptop later |
| Windows, x86 binary | a 32-bit test graph |
| Linux guest | Firefox and Chromium with Google Meet and Teams on the web |

If native ARM64 Zoom and Teams do not list DirectShow sources (checked in
B2's spike), that row is recorded as unsupported for the first release and
4D is planned for them (ADR-0009).

Also at exit, `privacy-reviewer` has passed the hand-over, and two limits
hold. They are this project's choice; no comparable project publishes
numbers (section 7).

- From the last consumer stopping to the camera's close beginning:
  within one second on macOS (the reader patience there is 0.5 s);
  within about three seconds on Windows (the count reads zero 0.4 s
  after a consumer's own exit on the guest and the patience is 2 s;
  after a kill of the consumer the count itself takes 1.6 s, so about
  four). The system's indicator after the close is measured on each
  system (ADR-0012's amendment of 2026-12-04; the limit was "indicator
  off within one second" on every system before it).
- The other participant in these checks is the maintainer's own second
  device, or a guest of task 0.1 that joins with no camera attached
  (agreed on 2026-11-30), so nobody else appears in a picture an agent
  may look at.
- With nothing reading Garim Camera: under one percent of one core over
  sixty seconds, with timers stopped rather than merely skipped.

Zoom on Linux and native x64 Windows are checked on the reference laptop
when it is used; until then they are recorded as untested.

### Phase 4. Quality (parallel)

- **4A Segmentation**: Selfie Segmenter gives a real `PersonSignal`, which
  enables `NoPerson`; background blur and replacement; the picker wired to
  real output. Required tests: a wrong `Absent` while `Holding` does not
  shortcut to `NoPerson`; a segmenter error ends in `Neutral`, not in
  `Unknown`.
- **4B Landmarks and the 3D mask**: Face Landmarker, pose solver, mask
  mesh and its artwork, shading, colour matching.
- **4C Performance** on the reference laptop.
- **4D Windows Media Foundation backend**, if phase 3 shows it is needed.

Each feature in 4A and 4B names its "model returns nothing" and "model
errors or times out" tests.

### Phase 5. Release

Notarisation and signing (on macOS a signing task on the maintainer's
Mac, below), installers, the opt-in update check with
minisign, translation and accessibility pass, help pages, the privacy
notice and the note about exam software, app icon exports, the third-party
licence bundle, release notes.

Windows signing: SignPath Foundation signs only projects that are already
released and known, and Azure Artifact Signing is not open to an
individual in Korea. The first Windows release is therefore unsigned or
signed with an OV certificate on a cloud HSM; the SignPath application
follows it.

Decided on 2026-12-08 (the coordinator, under the maintainer's
delegation): the macOS DMG's packaging, signing, notarisation and
stapling run on the maintainer's Mac, with the Developer ID identity and
the notary profile already in its keychain, as a signing task; no
certificate is exported to CI, and CI builds and checks the unsigned
bundle. The first Windows release is unsigned, and the SignPath
Foundation application follows the release.

Decided by the maintainer on 2026-12-09 ("윈도우는 나중에 할게. 맥먼저
완성하는걸로. 하지만 확인은 안하더라도 정식에 가까운 퀄리티는 만들어놔."):
release 0.1.0 is macOS only. Windows is released later; its work goes on
meanwhile to near-final quality without waiting for a person's checks.
What 0.1.0 still needs is in section 9 ("What 0.1.0 still needs"); the
Windows work and its limits are in section 10. Linux stays unreleased.
(Entered by the coordinator on 2026-12-09; wording to be reviewed by the
maintainer.)

## 4. What the maintainer sees

1. Phase 0: a test picture from Garim Camera in a browser on macOS.
2. Phase 1: the app window with every screen working on fake video; a test
   picture from Garim Camera in both guests.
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
- These have one owner each, and a track that needs a change there stops
  and reports it: the frozen types (serial task); the root `Cargo.toml`
  and `.github/workflows/` (one infrastructure worker at a time, sequenced
  by the orchestrator); `deny.toml` (the same worker, after the
  maintainer's approval); `i18n/` (A4); `BUDGETS.md` (A1);
  `THIRD_PARTY.md` (the orchestrator); the generated C header (A5).
- A track whose input is missing (weights, an ADR, a signing step) waits;
  the others go on.

## 6. What needs the maintainer

In person, where the session cannot answer for the maintainer:

- Accounts: the Apple developer account with its second factor and its
  Developer ID certificates; the account VMware Fusion's download asks
  for; a Windows licence if the guest needs one; a meeting account.
- Prompts: approving the camera extension and the camera permission in
  System Settings; administrator prompts in the guests (UAC, the sudo
  password); enrolling a signing key if the Linux guest uses Secure Boot.
- A second device to be "the other participant", where a guest cannot
  stand in for it.
- Agreeing, per session, before an agent looks at real camera output.

Decisions:

- Each ADR in 0.8 and at the start of A3, A5, A6, B2 and B3. The ADRs of
  0.3 were accepted on 2026-11-29.
- An ADR that changes a rule file or an earlier ADR lists the edits, and
  they go in with its approval. ADR-0006 to ADR-0009 did so for
  `licensing.md`, `orchestration.md`, `.claude/agents/implementer.md` and
  `privacy-reviewer.md`, `CLAUDE.md`, `rust.md`, `engineering.md`,
  `privacy-invariants.md`, `windows-dshow.md` and ADR-0002. The fuzz
  crate runs on the stable toolchain (ADR-0014), so no rule changes for it;
  its one `deny.toml` exception goes in with the first fuzz target, which
  waits for the codecs of B2 and B3 (decided 2026-11-30, section 9).

Later: the reference laptop, for 4C and the two untested rows of phase 3.

## 7. Precedents behind the hard calls

| Decision | What other projects do | What follows |
| --- | --- | --- |
| Windows on ARM gets an Arm64X filter; Intel and AMD get plain x64 | OBS builds a separate ARM64 module next to 32 and 64 bit ([CMakeLists](https://github.com/obsproject/obs-studio/blob/master/plugins/win-dshow/virtualcam-module/CMakeLists.txt)) and documents that enabling it for native ARM64 apps disables it for emulated x64 apps ([FAQ](https://obsproject.com/kb/windows-on-arm)). Microsoft names "a plugin that loads into either an x64 or Arm64 app" as a case for Arm64X ([docs](https://learn.microsoft.com/en-us/windows/arm/arm64x-pe)). softcam documents x64 and Win32 only | x86 and x64 as everyone ships, plus Arm64X on Windows on ARM so the clash OBS has does not arise; ADR-0009 records what Microsoft documents and what B2's spike must still show (that Arm64X fails to load on Intel and AMD is expected, not documented) |
| CI gates on instruction counts, not time | criterion's FAQ on cloud CI: "You probably shouldn't (or, if you do, don't rely on the results)" ([FAQ](https://bheisler.github.io/criterion.rs/book/faq.html)). rustc-perf compares instruction counts "because it has the least variation" ([README](https://github.com/rust-lang/rustc-perf/blob/master/collector/README.md)). rust-lang/compiler-builtins gates CI on instruction counts with a 5% limit ([PR](https://github.com/rust-lang/compiler-builtins/pull/1033/files)). Firefox Talos measures time, but on dedicated hardware ([docs](https://firefox-source-docs.mozilla.org/testing/perfdocs/talos.html)) | Instruction counts in Linux CI; wall-clock budgets on a named machine |
| Fuzz crate in its own workspace, nightly for it alone | cargo-fuzz "needs a nightly compiler" ([README](https://github.com/rust-fuzz/cargo-fuzz/blob/main/README.md)). rustls keeps a separate fuzz workspace and runs each target for ten seconds on every pull request, using stable with `RUSTC_BOOTSTRAP` ([Cargo.toml](https://github.com/rustls/rustls/blob/main/fuzz/Cargo.toml), [workflow](https://github.com/rustls/rustls/blob/main/.github/workflows/build.yml)). regex does the same ([fuzz](https://github.com/rust-lang/regex/tree/master/fuzz)). wgpu differs: its fuzz crate inherits the main workspace and CI does not run it ([Cargo.toml](https://github.com/gfx-rs/wgpu/blob/trunk/naga/fuzz/Cargo.toml)) | The rustls layout; the fuzzing ADR chooses between `RUSTC_BOOTSTRAP` as rustls does and a pinned nightly file |
| VMware Fusion as the hypervisor | Fusion: free for all use ([announcement](https://blogs.vmware.com/cloud-foundation/vmware-fusion-and-workstation-are-now-free-for-all-users/)), DirectX 11 for Windows 11 on ARM ([KB](https://knowledge.broadcom.com/external/article/315609/features-of-windows-11-vm-on-vmware-fusi.html)). UTM: Windows 3D driver experimental ([docs](https://docs.getutm.app/guest-support/windows/)), USB passthrough on Apple Silicon reported unusable ([QEMU issue](https://gitlab.com/qemu-project/qemu/-/issues/2178)). Parallels: shares the Mac's camera by default, paid ([guide](https://docs.parallels.com/landing/pdfm-ug/v20-en-us/parallels-desktop-for-mac-20-users-guide/use-windows-on-your-mac/using-the-built-in-or-external-webcam)). No virtual-camera project documents testing on Windows on ARM beyond OBS's FAQ | Fusion first, Parallels as fallback, both confirmed by task 0.1 |
| Windows signing after the first release | SignPath Foundation requires that the project "must already be released" and be known ([terms](https://signpath.org/terms)); pandoc and DB Browser for SQLite sign through it ([pandoc](https://pandoc.org/code-signing-policy.html), [sqlitebrowser](https://sqlitebrowser.org/blog/signing-windows-executables-our-journey-with-signpath)). Azure Artifact Signing: "individual developers must be located in the United States or Canada" ([quickstart](https://learn.microsoft.com/en-us/azure/artifact-signing/quickstart)) | First release unsigned or OV on a cloud HSM; SignPath afterwards |
| Camera released within one second; idle under one percent | No project publishes numbers. GNOME turns its camera indicator off after 500 ms ([source](https://github.com/GNOME/gnome-shell/blob/main/src/shell-camera-monitor.c)); NVIDIA Broadcast sleeps after 30 s without a consumer (`research_notes`, camera_in_use_auto_activation.md); OBS never releases the physical camera, and its Windows filter thread keeps ticking after Stop ([source](https://github.com/obsproject/obs-studio/blob/master/plugins/win-dshow/virtualcam-module/virtualcam-filter.cpp)). OBS's macOS extension stops its placeholder timer on the last `stopStream` by reference count ([source](https://github.com/obsproject/obs-studio/blob/master/plugins/mac-virtualcam/src/camera-extension/OBSCameraDeviceSource.swift)) | One second and one percent as project choices, measured as written in phase 3 |

Checked in task 0.1 on 2026-11-29 (they were open when this table was
written): the ARM Linux guest in Fusion offers OpenGL 4.3 core (renderer
SVGA3D, Mesa 26.0.8) and loads `v4l2loopback` with Secure Boot off; the
Windows guest reports Direct3D feature level 11_0.

## 8. Red-team record

Five red teams attacked the drafts: one on order, invariants and rule
collisions; one on the Mac and virtual-machine environment; one on each of
the two revisions; one on the fixes to the last blockers. The last one
left four small points (how the runtime library is fetched, the 2D mask,
the worker file and `deny.toml` in section 6, where the x86 binary is
registered); they were fixed as it specified and not run again.

| Finding | Severity | What was done |
| --- | --- | --- |
| The person signal was untyped, so a missing segmenter could be read as "nobody there" and pass the raw frame | blocker | `PersonSignal` with `Unknown` in 0.5; required test in A1 |
| The detection track needed weights and a runtime library nobody may fetch | blocker | The maintainer lifted the rule; task 0.6, owned by the session under `licensing.md`; provisioning in the dependency ADR |
| Signing was scheduled after the phase that needs it | blocker | Task 0.2 and spike S1 in phase 0 |
| Nothing could measure the 2018-laptop target | blocker | For macOS the target is measured on the Apple M1 (maintainer, 2026-12-04). For Windows and Linux: the reference laptop, used late; instruction counts in CI; no claim until measured |
| A Windows guest on ARM cannot load x86 or x64 filters into native ARM64 apps | blocker | Arm64X binary for Windows on ARM; exit table names the binary per check |
| An Arm64X binary alone would not load on Intel and AMD Windows | blocker | Three binaries; the installer registers by system architecture |
| Hard calls without cited precedent | blocker | Section 7; calls not yet made (daily signing profile, the meaning of "covered", the fuzz toolchain) are left to the task that decides them, with precedent |
| Workers were asked to add dependencies, which `orchestration.md` forbids | blocker | Amendment listed in section 6, approved with the dependency ADR |
| Phase 0 needed commands agents were blocked from, with no owner | blocker | The maintainer lifted the rules on signing tools, driver registration and kernel modules; the steps that need a person are in section 6 |
| Drivers, transport and runtime loading tried late; IPC ADR before any driver | warning | Spikes; transport ADRs after them; drivers as lane B |
| Driver safety had no exit test | warning | Six tests per driver with CI jobs |
| The hand-over from synthetic to real frames was undefined; a blessing type could be handed the raw frame | warning | `OutputFrame` built in one place after the cover trait succeeds; compile-fail test; `privacy-reviewer` at phases 2 and 3 |
| "Covered" was undefined; the "show as is" warning had no test | warning | Definition in A1; oracle per setting in phase 2; state row added to `docs/ui-spec.md` and tested in A4 |
| Phase 3 exits could not be met in the guests | warning | Exit table with named builds; "the other participant receives covered frames" |
| `garim-core` had no stable owner; speculative traits | warning | Types frozen at the end of phase 0; two-implementation rule |
| Unused workspace dependencies never reach the lock file | warning | Crates declare approved dependencies in 0.4 |
| The default mode 마스크 had no implementation until phase 4 | warning | A3's ADR chooses between a 2D mask and a fallback, with precedent |
| Timeout and panic tests unprovable in the vision crate; fuzzing needs nightly | warning | Moved to phase 2; fuzzing ADR at the start of A5 |
| Exit criteria without an oracle or a number | warning | Ground-truth sequences in A1; error inputs listed; limits with how they are measured |
| Reviewers missing from exits; no owner for capture | warning | One exit for both lanes naming the reviewers; A6 |
| Shared files without owners; one track owning two crates | warning | Owners in section 5; A5 and A6 split |
| The roadmap changed rules by itself | warning | Listed in section 6 as edits that go in with the maintainer's approval of the ADR |
| Phase 0 ordered types before the ADRs that shape them, and was too large | warning | Draft in 0.5, freeze after 0.8; the Windows and Linux spikes, the generator and two ADRs moved to their tracks |
| Agent-read screenshots of a real camera leave the machine | warning | "Development with a real camera" in `engineering.md`, agreed by the maintainer |
| Benchmarks run while other tracks build | warning | Quiet machine, stated in section 1 |
| Too many tracks for one orchestrator | warning | Not reduced, at the maintainer's direction: workers run in the background. The gates in section 5 stand instead |
| Zoom has no aarch64 Linux client; camera sharing unproven; GPU providers absent in guests | warning | Stated in section 1; checked in 0.1 |
| Windows signing from a VM; SignPath conditions | warning | Signing in CI; route in phase 5 |
| Phase numbering, MediaPipe-only build, Help, pseudo-locale, privacy notice, Media Foundation, Linux helper location, 4A tests | notes | Each placed in the task named above |

## 9. Progress and what waits for the maintainer

As of 2026-11-30. This section records what was done and what differs from
the text above; the sections above are changed only where the maintainer
has agreed.

| Task | State |
| --- | --- |
| 0.1 Machines | Both guests exist, powered off with a `clean-install` snapshot: Ubuntu 26.04.1 aarch64 and Windows 11 Pro on ARM 26H2, each 4 vCPUs and 6 GB. Left for later tasks: an egui window in each guest (track A4), a camera in each guest (spike S3), ONNX Runtime in each guest (task 0.6) |
| 0.2 Apple signing | Developer ID Application certificate, notarisation profile `garim-notary`, App IDs `me.netwalk.garim` and `me.netwalk.garim.camera-extension`, and a Developer ID profile for each. Left: approving the extension in System Settings (spike S1) |
| 0.3 First ADRs | ADR-0006 to ADR-0009, accepted |
| 0.4 Workspace and CI | Merged (#6). CI runs on Ubuntu x64 and ARM, macOS, Windows x64 and ARM; main requires a pull request and 14 checks |
| 0.5 Shared types, draft | Merged (#9); frozen after 0.8, see "The shared types are frozen" below |
| 0.6 Model and runtime | Done. The YuNet weights are merged (#8). `scripts/fetch_onnxruntime.py` (#17) downloads ONNX Runtime 1.31.0, checks its size and SHA-256, and unpacks one library per runtime identifier; it ran, and the library loaded, on the Mac (osx-arm64), in the Linux guest (linux-arm64, Python 3.14), in the Windows guest (win-arm64, Python 3.13 for ARM64 installed with winget) and on the five CI runners, which now fetch it in the `nextest` jobs |
| 0.7 Spikes | S2 done (#19) and S1 done (#22, #23). S3's hands-off parts are done (#25, #28, and the Windows part): nokhwa fails on the Mac's USB webcam and dies at drop on Windows; in the Linux guest it passes; unplug, sleep and wake remain for the session with the maintainer, see below |

Found on the way, to be used by later tasks:

- **Fusion.** A guest gets 3D only when started with `vmrun ... start`; with
  `vmcli Power Start` it falls back to software rendering without saying so.
  Fusion can also give a guest the Mac's camera as a virtual USB camera,
  so the reason section 1 gives for falling back to Parallels is weaker
  than written. The Windows guest has Secure Boot but no TPM (Fusion needs
  an encrypted VM for one, which its command line cannot set up); the
  installer's `LabConfig` values were used.
- **Windows guest.** MSVC builds x86, x64, ARM64 and ARM64EC, and an
  ARM64EC link produces an Arm64X image; x64 and x86 programs run under
  emulation. This supports ADR-0009; the filter itself is still B2's spike.
- **nokhwa on this Mac** (a pre-check outside the repository, counting
  frames only): the built-in camera and a Logitech C922 both open; asking
  the C922 for its highest resolution kills the process inside nokhwa's
  format code (the defect ADR-0008 names), asking for the highest frame
  rate gives 1280x720 at 30 frames per second, and asking for nothing
  gives 160x90. Spike S3 measures the rest.
- **ONNX Runtime.** `github.com/microsoft/onnxruntime` returned 404 on
  2026-11-29; the NuGet package 1.31.0 is intact and its hash matches the
  one NuGet publishes.
- **YuNet.** Upstream's README gives hard AP 0.708 in its text and 0.7503
  in its table; ADR-0006's "0.750 to 0.768" takes the upper figure from
  libfacedetection. The model card says so.

- **Spike S2 (#19).** Both YuNet files ran in `ort` and in `tract` on the
  five platforms and agreed; 2026may was removed (ADR-0006). ONNX Runtime
  1.31.0 produces telemetry although `ort` switches it off: ETW events on
  Windows, and on Linux and macOS a client that writes a device id and
  uploads to Microsoft. Two environment variables switch all of it off, the
  loader refuses without them, and CI checks every platform with a control
  run (ADR-0007). The maintainer then removed `tract`: one runtime, and a
  machine where ONNX Runtime cannot start shows the neutral frame.
  Building `tract` for Windows on ARM had needed clang, which no longer
  matters. For A2: any `RuntimeError` means no inference and a neutral
  output; a panic inside `ort` is caught at the thread boundary;
  `ort::sys` is not banned by `clippy.toml` and is reached only through
  `unsafe`. On every ONNX Runtime version bump: the CI telemetry checks
  must pass and the source is searched again for readers of
  `ORT_RUNNING_UNIT_TESTS`.

- **Spike S1, part 1 (#22).** A Developer ID signed and notarised camera
  extension, built from a CMake-generated Xcode project and signed with
  `codesign` after an unsigned build, was activated on the maintainer's Mac
  on 2026-11-30 by a faceless command-line container app: macOS registers
  the request and the maintainer approves it in System Settings (Camera
  Extensions). AVFoundation lists "Garim Camera" at 1280x720, 30 fps.
  Chrome 158 and Safari 26.6 open it through `getUserMedia`, and a page that
  reads the test picture back saw the bar move 8 px per frame and the frame
  counter advance in step; QuickTime Player shows it too. With Chrome and
  Safari reading together, closing Chrome left Safari's picture moving.
  The extension uses about 2.5% of a core while read and 0.0% when nobody
  reads. Removal by the same tool worked; macOS finishes the uninstall at
  the next restart ("terminated waiting to uninstall on reboot"). For B1
  and part 2: both browsers obtain permission by opening the default camera
  first unless the user picks the device in the prompt, so the product's
  first-run guide must say which camera to choose; a page cannot see device
  labels before permission. Not verified: the extension's own log lines
  (not readable without administrator rights), what happens when a client
  is killed (part 2 measures it with the feeder), a stock Mac (this one
  reports a custom System Integrity Protection configuration), and Zoom's
  browser test meeting (not tried; it asks to accept terms).

- **Spike S1, part 2 (#23): constants and their precedents.** The
  extension's sink asks the framework for the next sample; after an empty
  answer it waits 4 ms, doubling to a cap of 100 ms, and after a delivered
  sample it rests a third of a frame interval (11.1 ms) unless more are
  queued. Precedents for the numbers: FastBG backs off from 4 ms to 100 ms
  and rests 20 ms after a frame (`heathdutton/FastBG@fb03f5a`,
  `Extension/Relay.swift` L146-164); lensbar waits a fixed 5 ms
  (`andrew-craig/lensbar@11df387`, `LensBar/LensBarCamera/CameraDevice.swift`
  L39, L318-322); OBS polls on a timer three times per frame interval
  (`obsproject/obs-studio@6b658101`, `OBSCameraDeviceSource.swift`
  L278-288). What was open: how long to wait after an empty answer. A
  doubling wait keeps a silent or dead feeder from keeping the extension
  busy, which a fixed 5 ms does not, and it still reacts within a few
  milliseconds when frames return; so Garim takes the doubling range from
  the first and the rest after a frame from OBS. The staleness timeout is ten frame intervals (333 ms), after
  OBS's Windows camera (`shared-memory-queue.c` L194-217); Unity Capture
  uses 1 s and v4l2loopback a configurable value, off by default. FastBG
  and lensbar have no licence: only numbers and behaviour were taken from
  them. The sink stream source, the feeder and the reader-count handling
  were written clean-room: a specification team read both projects in full
  and wrote 97 numbered requirements, a screener went through each one
  against the sources (37 reworded, 15 facts corrected, 14 marked as
  context), and an implementer who had not seen the sources worked from the
  screened text; a final comparison found no copied code.
- **Spike S1, part 2 (#23): what was measured** on the maintainer's Mac on
  2026-11-30 with the notarised build (all pictures synthetic, read back by
  a page in Chrome 158; no camera opened, and the page did not open another
  camera because the permission was already granted).
  - The container app, run from a terminal, feeds the sink through the Core
    Media I/O C API. No permission prompt appeared and the app has no camera
    entitlement or usage string. A copy of the executable outside
    `/Applications`, re-signed ad hoc, fed it just the same: in this spike
    any local process can. The extension saw every feeder's signing
    identifier as absent (`CMIOExtensionClient.signingID` gave nothing for
    these command-line clients), so the ADR cannot assume that property
    identifies the host; it must find what does.
  - The sink's queue held 10 samples although the stream declares 1.
  - Delay from the feeder's timestamp to the extension's send: median
    33.1 ms (31.7 to 34.9 ms over 300 frames), about one frame interval,
    which is the cost of the timer-driven send. To a frame in the browser:
    median 71 ms, worst 89 ms while feeding.
  - Host absence, as seen by the page: with no feeder, the placeholder; a
    feeder killed with `kill -9` was replaced by the placeholder 349 ms
    later; one that stalled, about 300 ms after its last frame; a restarted
    feeder showed again within 160 ms of the process starting. Wrong
    buffers (640x480, or 1280x720 in another pixel format) were dropped (59
    of 60 counted) and the placeholder stayed.
  - Two feeders at once: the later one took the session; the earlier one's
    queue filled and it dropped 50 of 150 frames itself.
  - The reader-count property reached a listener 85 ms before the page got
    its first frame, and 13 ms after the page stopped. No poll was needed
    in either case.
  - The extension used about 2% of a core while read and 0.0% with no
    reader. Replacing the removed part 1 extension with this build asked for
    approval in System Settings again.
  - Not measured: a killed reader, two readers with one closing, replacing
    the extension while a feeder runs, sleep and wake, a Developer ID signed
    copy outside the app bundle, and Safari. The extension is left
    installed for lane B1.

- **Spike S3, Mac part (#25), 2026-11-30.** nokhwa 0.10.11 on the Mac's
  built-in camera and a USB UVC webcam; frames were counted and dropped,
  none shown or stored. Run under two deviations from ADR-0008 that the
  maintainer approved (recorded there): the Mac's sharing of crash reports
  stayed on, and others could be in view.
  - **Built-in camera: passes.** All three requests (closest to 1280x720
    at 30 fps, highest frame rate, none) gave 1280x720 at 30 fps: 300
    frames, median interval 33.3 ms, worst 36.7 to 52.7 ms; open 0.2 s,
    first frame 0.09 s later, stop 0.1 s. The system's tool (`ffmpeg`,
    300 frames) also read 30 fps. A second process saw the device in use
    while streaming and free one second after `stop` and after exit. No
    crash report or core file appeared.
  - **USB webcam: fails.** Asking for 1280x720 at 30 fps, and asking for
    the highest frame rate, both end in a panic inside nokhwa while the
    camera object is created (`nokhwa-bindings-macos` 0.2.4, `set_all`,
    `lib.rs` L1080: an uncaught Objective-C exception), before any stream
    opens; the process exits 101 and wrote no crash report. Only "no
    format" opens, at 160x90 (nokhwa takes the first format in device
    order), 300 frames at a 33.0 ms median. From the code: `set_all`
    matches formats by size only, keeps the last one of that size and the
    frame-rate range of whichever matched the rate; this webcam offers
    every size twice (two pixel formats with different rates), so the pair
    it sets does not exist. This is the defect ADR-0008 names, and it now
    covers the ordinary request, not only the highest resolution.
  - What nokhwa reports is not what the camera sends: it labels several
    native formats `YUYV` and asks the system for a converted output (the
    built-in camera's native `420v` arrived as 2 bytes per pixel). A6 must
    read the real format from the buffer, not from nokhwa's label. Creating
    a camera object already configures the device, so formats cannot be
    listed through nokhwa without touching it.
  - The in-use probe: the Core Media I/O "running somewhere" property
    showed use and release correctly; AVFoundation's "in use by another
    application" never changed. Unique identifiers are the same in both
    frameworks.
  - The system's tool read the USB webcam at 1280x720 at 10 fps when asked
    for 30 in `nv12`; whether 30 fps is reachable there (the device lists a
    second format at that size up to 60 fps) is not settled.
  - **Consequence.** ADR-0008 says that when nokhwa is the cause and no
    setting avoids it, the system moves to option 3 (capture code per
    system) by a new ADR. That is the case on macOS for this webcam.
  - **Still open in S3:** unplugging the webcam mid-stream, sleep and wake,
    for the session with the maintainer. Phase 0's exit ("all spikes") is
    not met.
- **Spike S3, Linux guest part (#28), 2026-11-30.** nokhwa 0.10.11 on
  Video4Linux, Ubuntu 26.04 aarch64 guest, the same USB webcam through USB
  passthrough, run by `scripts/run_spike_s3_linux.sh`. A guest shows that
  the code works, not how fast: the figures are compared with `v4l2-ctl`
  in the same guest and are not a native machine's.
  - **Passes every hands-off criterion as measured** (the example drops
    the camera right after the stop, so "after a stop" and "after the
    drop" are one reading; from the source the device is held until the
    drop). No abort, no call that did not return, the format asked for was the format granted, and the device
    was free at the reading 1.1 s after drop and after exit, in all four
    cases (the probe saw the example hold it while streaming each time).

    | Case | Granted | nokhwa, 300 frames | `v4l2-ctl`, 300 frames |
    | --- | --- | --- | --- |
    | closest 640x480 YUYV | 640x480 YUYV 30 | 38.3 s (7.8 fps) | 7.7 fps |
    | closest 1280x720 MJPEG | 1280x720 MJPEG 30 | 16.1 s (18.7 fps) | 18.9 fps |
    | highest-rate | 1280x720 MJPEG 60 | 8.2 s (36.7 fps) | 36.5 fps |
    | none | 640x480 YUYV 30 | 39.0 s (7.7 fps) | as the first row |

    Both tools deliver the same rate, far under the nominal one: the limit
    is the passthrough, not nokhwa. Open took under 20 ms, the first frame
    about 0.3 s, stop about 0.15 s.
  - **Findings for the trait (A6).** Every frame is handed out as the
    whole mapped buffer (1,843,200 bytes for each Motion-JPEG frame at
    1280x720), so the frame's real length is lost and a decoder gets
    padding (v4l 0.14.0 `io/mmap/stream.rs` L190-209). The wait for a
    frame has no timeout (L163). `none` took the first format in driver
    order whatever the device was set to before. Identifiers are empty, so
    a device is chosen by its `/dev/video<n>` number and a metadata node
    is listed beside the capture node under the same name.
  - **Guards as run.** apport stayed on in the guest (ADR-0008's
    deviation); both binaries were in the user's apport ignore list, no
    crash trace and no apport log line appeared, PipeWire's node for the
    camera was suspended, `v4l2loopback` was not loaded.
  - **Not measured on Linux:** unplugging, sleep and wake, a native
    machine's rates, PipeWire's camera portal.
- **Spike S3, Windows guest part, 2026-11-30.** nokhwa 0.10.11 on Media
  Foundation, Windows 11 on ARM guest (build 26300.9974), the same USB
  webcam through USB passthrough, run over OpenSSH (session 0) by
  `scripts/run_spike_s3_windows.ps1`; the comparison is OpenCV 5.1.0
  through the same Media Foundation path.
  - **Fails: the process dies when the camera is dropped.** In all five
    runs (two `none`, `closest 640x480 YUYV`, `closest 1280x720 MJPEG`,
    `highest-rate`) the example read its 300 frames, returned from
    `stop_stream`, printed `start=drop` and ended with an access violation
    (`0xC0000005`). The backend's `Drop` shuts Media Foundation and COM
    down before it releases the source reader (nokhwa-bindings-windows
    0.4.6 `lib.rs` L1231-1251). By ADR-0008 an abort is a failure and no
    setting avoids a drop.
  - **Up to the drop it works.** Capture from an SSH session is possible.

    | Case | Granted | nokhwa, 300 frames | OpenCV, 300 frames |
    | --- | --- | --- | --- |
    | closest 640x480 YUYV | 640x480 YUYV | 10.0 s (30.0 fps) | YUY2: 30.2 fps |
    | closest 1280x720 MJPEG | 1280x720 MJPEG | 10.0 s (30.0 fps) | granted NV12: 30.0 fps |
    | highest-rate | 1280x720 MJPEG | 6.0 s (49.7 fps) | granted NV12 at 60: 49.8 fps |
    | none | 640x480 YUYV | 10.0 s (30.0 fps) | as the first row |

    OpenCV cannot be made to keep Motion-JPEG (it chooses the native type
    by size and rate), so the two 1280x720 rows compare nokhwa's
    undecoded frames with frames the system decoded; they are not a
    like-for-like comparison and are given as read.
  - **Not readable here.** The granted rate: the backend reports the
    rate's denominator, so every run printed `fps=1` (`lib.rs` L952-953).
    Release: the sensor activity report listed the example while it
    streamed, also without streaming, but sent no report after the
    process ended, so "free one second later" stayed unknown in every run.
  - **Findings for the trait (A6).** `frame_raw` returns the real payload
    length (155 to 156 kB per Motion-JPEG frame at 1280x720) but copies
    and waits without a timeout; `stop_stream` keeps the device; the
    backend runs a type at its default rate when asked for its minimum or
    maximum, and drops 29.97 fps types (source lines in the research).
  - **Guards as run.** Error reporting was switched off for the whole
    guest and its service disabled, kernel dumps off (ADR-0008's
    deviation record). With the setting alone, each deliberate abort
    still made Windows create and delete entries in the machine's report
    queue, archive and temp folders, seen only by a file watcher; with
    the service disabled nothing was written, and the five access
    violations above left no file, no report and no event. One OpenCV run
    that ended normally saw two files created and deleted in the
    machine's `WER\Temp` eight seconds after it finished; no report
    followed and the cause is not known.
  - **Not measured on Windows:** unplugging, sleep and wake, a native
    machine, the DirectShow path.

Waiting for the maintainer:

1. **Spike S3's rest**: someone at the Mac to unplug the webcam and to
   sleep and wake it, in the one session planned in
   `research_notes/…/exceptional_situations_session.md`, after A6's macOS
   backend exists. (Capture itself is settled: Garim's own code on macOS,
   ADR-0013, and on Windows and Linux, ADR-0016, both accepted.)
2. **`about.toml`** still lacks `LGPL-3.0-only`, which `deny.toml` allows;
   no dependency uses it today.
3. **#10** (how old a plan may be) and **#11** (the neutral shade).

Added to later tasks by the work so far:

- **A2**: a test `lost_track_buffer_outlives_the_cover_grace_period`,
  reading `PolicyConfig::default().grace_period()` from `garim-core`; track ids start afresh on
  each capture generation; a test that ONNX Runtime is initialised in one
  place with telemetry off.
- **A3**: each cover is run through `assert_cover_writes_every_byte`, and
  tested against the privacy obligation written on the `Cover` trait; a
  cover placed from landmarks falls back to the box while `Holding`.
- **A4**: the tray icon comes only from bundled artwork and is written to a
  directory Garim owns.
- **A5 and the drivers**: the memory behind an output buffer is neither
  read nor written by anything else before the frame is published; a
  transport copies from the `OutputFrame` or releases its slot only by
  consuming it.
- **A6**: the capture side starts a new `CaptureGeneration` on open,
  device switch, format or size change, wake and resume, and numbers every
  captured frame; whether wake is handled by invalidating or by reopening
  is decided from spike S3; a format request that can kill the process is
  never issued.
- **Phase 2**: tests `wake_from_sleep_at_the_same_size_sends_the_neutral_frame`,
  `a_no_person_plan_is_not_reused_after_the_inference_timeout`, and "the
  cover step panics" among the inputs that end in the neutral frame; the
  output thread logs when an output frame's fallback or neutral state
  changes; the preview is derived from the output frame.
- **Phase 5**: the release workflow runs the model licence checker; a
  Linux package that bundles GTK carries its licence texts.
- **The shared types are frozen** (2026-11-30, after ADR-0017). From here
  a type in `garim-core`'s public surface changes only through a serial
  task. What the freeze settled: one working format after capture (BGRA,
  full-range sRGB, alpha `0xFF` on output; no colour field); a
  `CaptureTime` on every frame, on the system's sleep-counting clock,
  never read inside core; the plan-age limit as a duration in
  `PolicyConfig` (500 ms, provisional, issue #10) with the grace period
  (500 ms, provisional, issue #33), neither settable outside core;
  capture error kinds, each ending in the neutral frame, and the two new
  recoveries (wait for the user, wait for the device); `CoverRegion` with
  its track and `CoverStyle` as variants only; an output written only
  into a lent slot and handed on only as a `Published` proof that borrows
  the slot's bytes; cover plans built only inside core. Left to their
  first users: the frame pool and the hand-off between threads (A6),
  whether landmarks carry a presence value (4A), settings (A4). Two
  conventions the compiler cannot check go to `garim-vcam`'s tests and
  the privacy review: a transport sends exactly the bytes of the proof,
  and lends the whole region its driver reads.

- **A5.1, the virtual camera's traits** (2026-11-30). `garim-vcam` has
  `VirtualCamera` and `CameraUsageMonitor`, both sealed, with fakes behind
  the `fake` feature. A transport composes into a private staging buffer
  and hands the driver a copy of the proof's bytes, so the second
  convention above moves to the hand-off: the copy writes every byte of
  the picture, and bytes of a driver buffer beyond the picture are only
  ever written by Garim. The doc comments of `OutputLoan::new` and
  `Published` in `garim-core` still describe composing straight into
  driver memory; a serial documentation task corrects them. What the
  types enforce: a proof cannot leave `send_with`, a proof from other
  memory is refused, and the staging bytes are readable only as a
  proof's. What stays a convention until the first real transport
  (A5.2, which must add `the_enqueued_image_buffer_comes_from_the_pool`
  and `the_enqueued_buffer_lies_outside_the_staging_range`): the
  hand-off copies exactly the proof's bytes. An unknown reader count is
  neither zero nor above zero, and the host does not open the physical
  camera on it. The convention test and CI's tree check now cover four
  test-only features (`garim-core` `test-support`, `garim-vcam` `fake`,
  `garim-capture` `fake`, `garim-vision` `test-hooks`).
- **A4, task T1a: the state table as a pure function** (2026-11-30).
  `garim-app` has a library with `view_model`: `state_row` and
  `state_view` turn the pipeline's status into the row of ui-spec 4
  (badge, tone, picture area, action) as message identifiers, with no
  text, clock or window. While "show as is" sends a bare face to a
  reader, or to a reader count that cannot be read, that row outranks
  every other in the window; a test over all 1,344 inputs pins the whole
  order. Left out on purpose, each under the open question that owns it:
  the rows for start-up, nobody in the picture, a stopped pipeline and
  inference unavailable; the strip for "normal camera in use" without an
  application name; the tray glyph while a bare face goes out; the state
  sentence of the tooltip. No `.ftl` file yet: the strings, their English
  source text and the file checks come with T1b.
- **Lane B2's spike, part 1** (2026-11-30): a DirectShow source filter,
  "Garim Camera", that sends a test picture drawn in code
  (`platform/windows/`; a spike CLSID, which the product filter does not
  keep). In the Windows 11 on ARM guest (build 26300, Visual Studio Build
  Tools 17.14, Smart App Control state 2, the DLLs unsigned):
  - The four trees build without warnings; the unit tests pass as ARM64,
    x64 and x86; the Arm64X DLL loads from an ARM64 and from an x64
    process; every DLL carries control-flow guard, dynamic base and NX,
    the x64 one CET, and none depends on a separately installed C runtime.
  - One registration of the Arm64X DLL plus one of the x86 DLL lists the
    camera in both registry views. The test program reads it as ARM64, as
    x64 (emulated, through the same Arm64X DLL) and as x86: I420, YUY2 and
    NV12 at a median interval of 33.3 ms, no repeated frame, restart,
    pause, a consumer's own allocator, a sample one byte short (nothing
    written past it), failing and flushing consumers, Stop called from
    inside the consumer, and unload.
  - Edge 158 (ARM64, headless, started over SSH) lists "Garim Camera"
    through `getUserMedia`, opens it at 1280x720 and 30 frames per second,
    and the page reads the moving bar and the counting frame index.
  - Two readers at once (Edge and the test program, ARM64 and x64): both
    read and neither repeats a frame; closing Edge leaves the other
    reading. While Edge starts, the filter's thread in the other process
    misses deadlines (gaps up to 214 ms; 7 and 14 ticks skipped in 300),
    which the test program's steady-state limit counts as a failure of
    that one pass; alone, and once Edge is up, no tick is skipped. The
    filter skips and does not burst, as designed. Whether its thread
    should ask for a higher priority is a question for the lane's design,
    with precedent.
  - A browser that has listed the camera and reads nothing: the DLL is
    loaded in one Edge process, which used 0 ms of processor time in 60 s.
  - Removal leaves both registry views clean; no crash report appeared.
  - Not done, and why: Chrome x64, Firefox and Zoom are not installed in
    the guest, and nobody is logged on at its desktop (a meeting
    application's preview needs one), so the rows "Chrome x64", "Firefox
    ARM64", "Firefox opened and closed twenty times" and "Zoom ARM64 and
    x64" wait for the maintainer. CI's two new jobs first run with the
    pull request.

- **The maintainer's decisions for phase 1** (2026-11-30; items 1 to 12
  "as recommended" in the designs of A1a, A2, A5 and A6, item 13 the same
  day):
  1. A face lost among several, past the grace period: while another face
     is detected or held, its remembered region stays covered (ADR-0004).
     Since 2026-12-05, only a face whose track is confirmed is remembered
     (ADR-0004's amendment of that day).
  2. The allocation-counting harness uses a test-only
     `unsafe impl GlobalAlloc` (`rust.md`).
  3. What `ort` and ONNX Runtime allocate inside a run is excepted from
     the hot-path rule; four Rust allocations per run (ADR-0007).
  4. The capture trait hands out a `PooledFrame` (ADR-0013).
  5. The minimum macOS version was 13.0 (ADR-0013) until 2026-12-03; since #333 the host bundle declares 14.0 and Garim's Swift code builds for 12.3 (issue #294).
  6. Time comes in on the frame's stamp; no clock type (`testing.md`).
  7. Faces smaller than about 48 px at 720p (about 3.6 m from the camera)
     are not reliably covered. Provisional rule: score >= 0.3 and box
     height >= 32/720 of the frame height; issue #38 tracks it.
  8. `MAX_FACES` = 32; beyond it the neutral frame.
  9. A one-slot newest-wins mailbox is a bounded channel (`rust.md`).
  10. A run that never returns keeps the designed handling (the thread is
      abandoned and the neutral frame goes out; after a second loss the
      app needs a restart); a child process would need its own ADR.
  11. The first fuzz target and `fuzz/` wait for the codecs of B2 and B3
      (ADR-0014).
  12. `block2` and `dispatch2` are direct dependencies of `garim-vcam`'s
      macOS transport (ADR-0011).
  13. A new face that finds no free record gets the neutral frame; no
      record is dropped (ADR-0004).
- **A6, task 1: the capture trait, the pool and conversion** (2026-11-30).
  `garim-capture` has the `Capture` trait, a pool of `consumers + 2` BGRA
  slots written only while nobody else holds them, a one-slot newest-wins
  mailbox per consumer, and the one conversion of NV12, UYVY, YUY2 and
  BGRA pictures into the working format, cropped to fill and centred
  (`yuv` 0.8.21, ADR-0016, required as an ordinary version, not an exact
  pin). Every error and timeout ends in a `StageError` and the neutral
  frame; a `Debug` of a picture prints lengths, never pixels. Found in
  review and fixed: `yuv` skips a row pair that is short of a whole
  chunk without an error, so a cropped or minimally long NV12 picture
  left its last two rows unwritten and an earlier frame's pixels went out
  under the new stamp; every output row is now tested for every layout.
  An allocation test with a counting allocator local to that test file
  shows no allocation per frame after open. Medians on an Apple M1 under
  load, 1280x720: NV12 about 0.25 ms, UYVY and YUY2 0.33 to 0.62 ms, far
  under the 11.1 ms budget; `BUDGETS.md` takes its rows with A1c. Left
  for task 2: the macOS backend, the removal of nokhwa and of the
  `expect(dead_code)` marks on the publisher, `NoBackend` only where no
  backend exists.
- **Lane B2's spike, part 1, the rows added later** (2026-11-30, after the
  maintainer allowed installing Chrome and Firefox in the guest). Firefox
  160 (ARM64, headless) lists "Garim Camera", opens it at 1280x720 and 30
  frames per second and reads the moving picture; opened, read and closed
  twenty times: twenty passes, no process left, no crash file. Chrome
  x64 is not installed: `winget` reported success twice (the enterprise
  MSI) and left only the updater, cause not found; an x64 consumer
  reading the Arm64X DLL is covered by the x64 test program. Zoom still
  waits for someone logged on at the guest's desktop.
- **A1a, the cover policy** (2026-11-30). `garim-core` has `CoverPolicy`
  (`policy.rs`): rows checked in the order inference error, time going
  backwards, new generation, more than `MAX_FACES` (32) tracks or a
  repeated id, no free record, then the outputs. Margins reach 0.1, 0.3
  and 0.5 of the box per side; a held or remembered region 1.1, 1.1 and
  1.5. The policy's grace period (500 ms) decides when a lost face stops
  being held, not the tracker's longer buffer. Found by the red team
  running its own sequences against the implementation, and fixed in the
  design first: after time went backwards a face detected one frame
  earlier lost its grace and could go out bare under "show as is" (now
  that row changes no record); a face seen only on a refused frame was
  not held (now a neutral window of one grace period follows the last
  refused frame); a person returning under a new id while the old id was
  still predicted was refused on alternate frames (a stale prediction
  under a detection adds no record). Eight mutations of the code are each
  caught by a test; the property tests check detected and held faces
  against a ledger the test keeps itself, and a third of their cases
  reach a full table. Costs of the decided rules, as accepted: a
  remembered patch stays where someone left (since 2026-12-05, only a
  confirmed track's; ADR-0004's amendment); with the 64 records full a
  new face keeps the frame neutral while it stays in the picture. For
  A2: at most one track per id per frame, or the frame is neutral. For
  A3: a region's track may be `None` for a held or remembered face.
  Still owed by a serial documentation task: the comments in `cover.rs`
  and `signal.rs` that call the margins and the grace period provisional
  (issue #33 closes with it).
- **A2, the detector and the tracker** (2026-11-30). `garim-vision` has
  `YunetDetector` (frames of 1280x720, 1920x1080, 640x480 and 640x360
  only, reduced by whole-number block averaging; the provisional rule of
  issue #38; NMS at 0.3; more than 750 boxes is an error) and
  `FaceTracker` (greedy association by box overlap at 0.3; a missed face
  held for 1 s as `Predicted`; ids never reused in a generation; more
  than 32 faces is an error). Measured: no allocation in Garim's code per
  `detect` or `update`; four allocations and two reallocations inside
  `ort`'s run (ADR-0007's note corrected from the source count of four).
  Medians on an Apple M1 under load: pre-processing 0.85 ms at 720p and
  1.8 ms at 1080p, decoding and NMS 0.08 to 0.23 ms, tracking 0.05 ms,
  one whole `detect` at 720p 17.3 ms; `BUDGETS.md` takes its rows with
  A1c. Fifteen mutations of the code were caught by the first test suite
  and four gaps were closed after review (the NMS threshold was pinned by
  no fixed input; the broken-detector path; two property tests that a
  stub passed). Handed to phase 2's design: a run that is slow or never
  returns needs the pipeline's own time limit and a test there; after a
  detect error the tracker's `update` is skipped and the frame is
  neutral, with a test; `NoPerson` must keep coming from the person
  signal, never from an empty detection list, because the rule drops
  small faces.
- **A6, task 2: the macOS capture backend** (2026-11-30).
  `garim-capture` has `AvFoundation` on the objc2 bindings of ADR-0013
  (`objc2-av-foundation`, `objc2-core-media`, `objc2-core-video` 0.3;
  `objc2-io-surface`, which the ADR also names, is not used and not
  added). nokhwa and the 46 packages only it pulled in are gone, and CI
  no longer installs `libclang-dev`. What the code does: one device format
  gives size, code and rate (exact size first, a crop only when one side
  matches; Chromium's rate tolerance 0.001); the device's own YUV code is
  asked of the system, `420v` for Motion-JPEG; every plane is bounded by
  `CVPixelBufferGetDataSize` as Chromium does, and a buffer that fails
  is refused; unplug, runtime errors and interruptions reach every
  receiver, and a silence is checked against the device at most once a
  second; one tear-down serves a failed open and `Drop`, and drains the
  capture queue before the delegate is released (no precedent drains;
  Apple's header is silent). No real camera was opened by any worker,
  reviewer or test. External webcams are found through
  `AVCaptureDeviceTypeExternalUnknown` on every macOS version, because
  the binding links `External` strongly and the binary would not load on
  macOS 13; both symbols are linked strongly, so if Apple removes the
  deprecated one the app will not start: watch the SDK's release notes.
  The example `spike_s3` runs on the trait (`list`, `open`, `watch`).
  Still to be shown with the maintainer at the Mac, in this order: both
  cameras deliver buffers with a non-zero data size (else every frame is
  refused and only the neutral frame goes out); the format and pixel
  code actually delivered; unplug and replug; sleep and wake; the camera
  light off after close; whether `deviceWithUniqueID` keeps returning
  the same instance; a permission prompt left open by a process that
  exits. For phase 5's release check: the four new crates ship no
  licence file, so the generated licence bundle must be read for their
  texts.
- **A1c, the policy's allocation tests and `BUDGETS.md`** (2026-11-30).
  `CoverPolicy::update`, `reset` and `compose` allocate nothing after
  construction: a script of 18 frames takes every branch of the policy's
  rows, and an allocation planted in each of 23 branches of a copy of the
  policy fails the test. `crates/garim-core/benches/BUDGETS.md` lists
  every hot-path benchmark with its measured median and sets only the two
  budgets that have a source (the 33.3 ms frame period; 11.1 ms for the
  NV12 capture conversion). It says itself that this does not yet meet
  the rule of a budget per function. Waiting for the maintainer: a split
  of the frame period per stage, and, for Windows and Linux, a
  measurement on a 2018-class laptop, which nobody has made (for macOS
  the reference machine is the Apple M1: maintainer, 2026-12-04). Open finding against the 720p30 target:
  one whole detection has a median of 17.4 ms on an Apple M1 under load,
  more than half of one frame period for one stage. Still owed: a
  measurement on a quiet machine (under load the same code gave medians
  up to three times apart between runs); one shared allocation harness
  in place of the four local copies (a module in `test_support` needs
  the maintainer, because it relaxes `forbid(unsafe_code)` under the
  feature; a file shared across crates needs precedent); the `/bench`
  skill names a fixtures directory that does not exist.
- **A5.2, the macOS transport** (2026-11-30). `garim-vcam`'s `SinkCamera`
  feeds Garim Camera's sink stream (ADR-0011): compose into the private
  staging buffer, copy into a pool buffer with every padding byte
  zeroed, unlock, wrap in a sample stamped with host time, enqueue. The
  two tests A5.1 made obligatory exist
  (`the_enqueued_image_buffer_comes_from_the_pool`,
  `the_enqueued_buffer_lies_outside_the_staging_range`). The reader
  count is `Known` only for the canonical decimal text the extension
  writes; anything else is `Unknown`. `NotOwner` is judged from the
  queue's count over a 2 s window, provisional on one precedent. The
  send path allocates nothing in Garim's code. Proven without the
  extension only: no automated test starts a stream on the real device.
  Waiting for the maintainer's hands-on session: the six `#[ignore]`
  rows of `crates/garim-vcam/src/macos/tests.rs` and the checks listed
  at the top of that file (among them whether removing a listener waits
  for a callback in flight, which the documentation does not settle).
  Known limit: when the stream stop fails the queue is not drained, so
  up to its capacity of old samples is leaked and only the extension's
  freshness gate keeps them from being shown late. Next: A5.3, the
  usage monitor.
- **A1b, the policy's named scenarios** (2026-11-30).
  `crates/garim-core/tests/policy_sequences.rs` runs thirteen scripted
  scenarios (fifteen sequences) through the real `CoverPolicy` and
  `compose` under all four face-lost settings and three margins. A
  ledger keyed by ground-truth identity, restated from ADR-0004 and the
  maintainer's decisions and importing nothing from the policy, judges
  the state and the pixels of every output frame. The real policy passes
  every frame; eighteen deliberately wrong policies are each rejected by
  a named scenario, among them one that forgets a remembered face after
  2 s and one that does not enlarge a held region. What it does not
  prove: anything about a real cover (the cover is a stand-in that marks
  the plan's regions); the margin setting's reach (the policy's unit
  tests do); faces under 16 px or never detected (decision 7, issue
  #38: counted as residuals, and every scenario but the declared
  neighbour case asserts none). For A3's design: the renderer needs its
  own oracle for blur strength and smoothing. For phase 2: the same
  sequences use only the public API, so they can drive the whole
  pipeline. Owed in the serial documentation task: `Cover::cover`'s doc
  should say that under `Covered` and `Holding` pixels outside every
  region may be the camera's.
- **A5.3, the macOS usage monitor** (2026-11-30). `garim-vcam`'s
  `SystemUsage` implements `CameraUsageMonitor` (ADR-0012 rule 4): each
  `snapshot` reads the Core Media I/O device list and, for every device
  but Garim Camera, "running somewhere". Unreadable or dead is `Unknown`,
  never `NotInUse`; the held device is `InUseByGarim`; a device whose UID
  cannot be read, is over 1024 units or is not valid Unicode is left out.
  Decided against the plan's listeners, on precedent: projects that must
  report a change at once use listeners and read again in each callback
  (`objective-see/OverSight` `AVMonitor.m`, `Hammerspoon/hammerspoon`,
  `AerialScreensaver/Aerial`, `home-assistant/iOS`); projects that ask at
  a moment of their own poll every device with no listener
  (`timrogers/litra-autotoggle` `src/macos_camera.rs`, 500 ms, a failed
  read keeps the previous state; `macadmins/nudge`;
  `samuelcolvin/nextcall`). The trait is poll-only, so Garim polls. One
  `snapshot` took 3.5 µs in a debug build with two devices. Constraint
  found in litra-autotoggle: the system updates the device list on the
  main run loop, so the list follows plug and unplug only while the
  owning process's main thread runs its loop. The real property reads
  are proven by no automated test. Waiting for the maintainer's hands-on
  session: the state follows a physical camera opened and closed by
  another program (OverSight reports the value sometimes staying on, on
  Apple Silicon); a camera plugged or unplugged while the app runs
  appears and disappears; Continuity Camera as the held device reads
  `InUseByGarim` (the equality of the capture id and the Core Media I/O
  UID is proven for a built-in camera and one USB webcam only); reading
  the property lights no camera and raises no prompt. For phase 3:
  `FakeUsageMonitor` compares Garim Camera's UID exactly, the real
  monitor ignoring ASCII case.
- **`garim-core`'s stale doc comments** (2026-11-30). The comments that
  merged work had made untrue now say what the code does: the grace
  period (500 ms, no longer provisional; issue #33 closed), the margin
  fractions, the staging buffer in `OutputLoan::new` and `Published`,
  and where a `Cover` may leave camera pixels. Waiting for the
  maintainer: `PolicyConfig::max_plan_age` (500 ms) is still provisional
  (issue #10); no track has chosen it.
- **A3.1, the covers that need no artwork** (2026-12-01). `garim-render`
  has `FrameCover`, the first real `Cover`, with `RenderSettings` (style,
  cover colour as BGR from the caller, mosaic size). Under `Covered` and
  `Holding`: the camera picture with every region filled (얼굴 전체) or
  mosaicked (모자이크). Under the face-lost settings: a strong blur of
  the whole frame, a solid whole-frame cover, or the camera picture.
  CPU, integer arithmetic, own code, no run-time dependency, no
  allocation per frame. Decided in the design, with precedent, and
  provisional (issue #49, for the maintainer to confirm):
  - Mosaic: blocks across the region's longer side, 잘게 12, 보통 8
    (the inference of `cover_artwork_and_2d_mask.md` Q3), 크게 5 (no
    exact precedent; below the 6x7 blocks per face McPherson et al.
    2016 still identified). Area-averaged, grid anchored to the frame.
    Filled instead of mosaicked: a region whose block would be under
    2 px, a strip under 2 px thin, and a region touching two
    perpendicular frame edges (clipped on both axes its size no longer
    tells the face's scale; no precedent, falls back to the stronger
    cover).
  - Strong blur: the frame reduced to about 80 px on its long side,
    four box blurs of radius 2, bilinear back up: a standard deviation
    of about 3.5 % of the long side at every size, matched to Signal's
    whole-image blur. Borders clamp, as Signal's blur (RenderScript),
    Pillow and `obs-composite-blur` do; OpenCV and Chromium's backdrop
    blur mirror; Skia and the W3C default treat the outside as
    transparent, which would darken an opaque frame's borders. Limit:
    across a frame edge the effective strength is about 0.6 of the
    interior's (any border rule folds the kernel there).
  Neither is called safe anywhere: a network trained on mosaics
  identifies faces through all three sizes. Interim, not to ship (issue
  #50): 마스크 and 이모지 draw the plain fill and a whole-frame image
  draws the solid colour until A3.2. Measured on an M1 at 720p
  (medians): pass-through, fills and mosaics of one to eight faces 0.27
  to 0.51 ms; strong blur 3.55 ms. Finding (issue #51): the mosaic costs
  the sum of its regions' areas, and 64 near-full-frame regions took
  29 ms at 720p and 65 ms at 1080p, at or past a frame period; late
  frames, not exposure; phase 2's design decides (a cap on the area,
  merging regions, or the pipeline's time limit). Twenty-nine wrong
  implementations are each caught by a test. Waiting for the maintainer
  before A3.2: the PNG decoder (with A4's design, ADR-0007), who draws
  the mask artwork, the six emoji, and phase 1's minimum set of styles.
  For phase 2: `CoverRegion` carries the clipped rect only, so a face
  clipped at one edge gets blocks up to its aspect ratio finer; the
  caller rebuilds `FrameCover` on every new capture generation.
- **P2.1, the frame loop on fakes** (2026-12-01). `garim-app::pipeline`
  runs an inference thread and an output thread between one camera
  receiver and one virtual camera, generic over the detector (`Detect`),
  the cover and the camera, and tested on the crates' fakes only; no
  real camera, model, ONNX Runtime or driver is touched, and `main` is
  still empty. Decided, with precedent:
  - **A plan covers only the frame it was made for.** The inference
    thread hands each frame together with its own plan to the output
    thread (one receiver, a one-slot newest-wins mailbox), so a cover is
    drawn where the face was in the very frame sent, however fast it
    moves; the output rate is the inference rate. MediaPipe
    (`face_detection_mobile_gpu.pbtxt`, `synchronization.md`) and deface
    keep result and frame together; obs-backgroundremoval and
    obs-face-tracker draw the newest frame with an older result. A
    misplaced cover is a bare face; a lower frame rate is not. Cost: on
    a machine where one detection takes longer than a frame period the
    output falls below 30 fps (17.4 ms on an M1; a 2018-class laptop is
    unmeasured). This settles both bullets of issue #10's "old plan"
    question for this loop; `max_plan_age` itself stays provisional.
  - **Inference that hangs.** ONNX Runtime has no run timeout and no
    project found documents a watchdog that falls back; the output
    thread sends the neutral frame itself when no frame-and-plan
    arrives within `output_limit`, and does not send a pair older than
    that in capture time (measured on the injected sleep-counting
    clock, ADR-0017; checked when taken and again after the cover
    drew). Ceiling 333 ms (ADR-0011's driver freshness); the value is
    P2.2's. Residual: a sleep that begins in the about one millisecond
    between the last check and the copy into driver memory can still
    send a frame from before it.
  - **After a panic** the detector, tracker and policy (inference) or
    the cover (output) are dropped and built again; MediaPipe destroys a
    failed calculator, obs-backgroundremoval keeps its session.
  Every error, timeout and panic ends in the neutral frame: tests for a
  camera unplugged, a capture timeout, a device switch, a frame of
  another size, inference errors, a hung detector, a late pair, a pair
  from before a sleep, panics in inference and in the cover, stages and
  a camera that cannot be built, a failed send, and stop. Twenty-five
  wrong implementations tried by the implementer are each caught by a
  test, and so were the red team's, except one in the plan hand-off that
  a unit test of the mailbox now catches; the loop allocates
  nothing per frame. `garim-vcam`'s fake gained an observer for these
  tests (task 1). Not done here, for P2.2 and partly with the
  maintainer: `main` with the two ONNX Runtime switches and ADR-0007's
  emptied-environment test; core dumps and error reports off
  (ADR-0008); the real detector behind `Detect` ("model fails to load"
  and "runtime cannot be initialised" are tested only as a factory that
  fails); the real camera and `SinkCamera`; `garim-capture`'s capture
  clock made public for the loop; the values of the two limits; start-up
  time; wake from sleep on the real system; the preview (after A4).
  Open for the maintainer: `testing.md` says "there is no clock type",
  while this loop takes an injected clock because ADR-0017 needs the
  sleep-counting one; the rule's wording should say which. Not checked
  from the Mac: `garim-app`'s clippy for a Linux target (GTK through
  `tray-icon` does not cross-compile here); CI builds it. A1b's
  sequence generator still lives in `garim-core`'s integration tests;
  the loop's sequences are a small local script.
- **The maintainer's decisions of 2026-12-01.** Asked with the
  orchestrator's recommendations and answered "all as recommended",
  then three more answered one by one:
  1. The two ONNX Runtime switches in `main` and the emptied-environment
     test belong to the task that first calls `onnx_runtime` from the
     product binary (`main`), not from `garim-app`'s library code or
     tests (ADR-0007 and phase 2's text reworded). P2.2a, the real
     detector behind the frame loop's `Detect`, proceeds.
  2. On Windows the Media Foundation libraries are delay-loaded and
     checked before the first call (ADR-0016, amendment): linker
     arguments from the build scripts of `garim-capture` and
     `garim-app` (not `.cargo/config.toml`, whose flags a `RUSTFLAGS`
     variable replaces, as CI's does) and the Media Foundation feature
     on CI's server runners follow.
  3. Motion-JPEG frames without Huffman tables: the Linux backend
     inserts the nine-byte `AVI1` marker and lets `zune-jpeg` fill the
     empty slots; no tables are inserted and nothing is parsed
     (ADR-0016 reworded). The fuzz target ADR-0016 asked for falls away
     with the parsing.
  4. ADR-0018 accepted as drafted: core dumps and error-report memory
     are switched off at start-up by system calls in
     `garim-app::harden`; `libc` and `windows-sys` become direct
     dependencies; `rust.md` names the module as a third `unsafe`
     exception. Its unverified cases stay hands-on or guest checks.
  5. ADR-0019 accepted as drafted, with the model's hash check (`sha2`):
     fixed places beside the executable, the Rust host as `Garim.app`'s
     main executable with a camera usage string;
     `privacy-invariants.md` allows reading the two files from the
     installation.
  6. Inside the test guests (Linux and Windows) an agent may use
     `sudo` and elevated commands for whatever the work needs (first
     answered as `modprobe` and `rmmod` in the Linux guest only, then
     widened the same day); never on the Mac. Passwords stay the
     maintainer's: this works only where no password is asked. What
     is changed in a guest is recorded.
  7. Track A4's open points, as recommended in its plan: M1 the app's
     own top bar; M3 option (b) for platform code; M4 the tray-icon
     `ksni` feature on Linux (its Unlicense needs a `deny.toml` change,
     which is confirmed again when that change is made); M6 the new
     rows of the UI specification; M10 the "not running" pictures by an
     amendment of ADR-0012; M11 high contrast deferred; the warning
     glyph in the tray while a bare picture goes out under "show as
     is". Still the maintainer's to choose: M2, the notice card, which
     has no recommendation.
  Not decided by this answer because nothing was recommended: A3.2's
  questions (who draws the mask artwork, the six emoji, phase 1's
  minimum set of styles; the PNG decoder goes with A4's design).
  Standing as provisional: issues #49, #10, #51; the per-stage budgets.
- **A6 task 3, step A of four: the shared format choice** (2026-12-01).
  The Windows capture backend (ADR-0016) is built in four steps, each
  its own pull request: A the choice, B the Media Foundation gate with
  delay-loading and CI, C samples and the callback on samples built in
  memory, D the owner thread with open and close. Step A:
  `choose_format` moved from the macOS backend to
  `crates/garim-capture/src/choose.rs` unchanged (the same 99 macOS
  tests before and after), with the ranking as a parameter; and
  `choose/media_foundation.rs`, the pure choice among a camera's native
  media types (NV12, YUY2, Motion-JPEG), not yet called. It groups
  types by subtype and size and sorts them, so the answer does not
  depend on the order a camera lists them in (first written without
  the grouping: 29.97 or 15 fps was opened for a request of 30
  depending on listing order). Tested on the Mac and in the Windows
  guest (44 tests there, through `scratchpad/winguest/run.sh`, which is
  how workers run Windows tests). The order of preference is the
  merged macOS one and the docs now say it: a rate containing the
  request first, then exact size before cropped, then the lower
  maximum, then the pixel format. Open, issue #59, to decide with
  precedent before step D and for the maintainer to confirm since it
  changes macOS too: when no rate contains the request the highest is
  opened (24 and 120 offered, 30 asked: 120), where the plan said the
  nearest. For step D, not settled yet: a guard against a second open
  while a detached owner thread still closes; the bound on open; a
  cited precedent for holding the reader's lock across the next read
  request. Part 2, with the maintainer, blocks any Windows release: a
  real camera, the drop, unplug, sleep and wake.
- **Two rule changes approved by the maintainer** (2026-12-01):
  `engineering.md` allows `cfg(target_os)` in `garim-app`'s `harden`
  (ADR-0018) and `install` (ADR-0019) modules, which those ADRs need;
  `licensing.md` records that the Microsoft C++ runtime and toolchain
  libraries a Windows build links (`delayimp.lib` among them) are system
  libraries and need no `THIRD_PARTY.md` row.
- **P2.2a, the real detector in the frame loop** (2026-12-01).
  `garim-app::pipeline::yunet`: `YunetDetector` implements the loop's
  `Detect`, and `yunet_factory` loads ONNX Runtime and the model for
  `Pipeline::start`. Every load failure (runtime missing, a relative
  path, not a library, a telemetry switch unset, model missing or not
  the model, an invalid rule) is `Fatal` for the pipeline that met it:
  neutral frames, the failure in the status, no rebuild; a new pipeline
  tries afresh. No project read retries a failed load on a timer
  (obs-backgroundremoval's rewrite, OBS `nv-filters`, MediaPipe); the
  old obs-backgroundremoval passed the raw frame on such a failure and
  its rewrite reversed that. Tested through the whole loop on the fake
  camera and the fake virtual camera with the real runtime and model:
  a blank scene follows the face-lost setting and the model ran once
  per frame; each failure ends in neutral frames under "show as is".
  Nine wrong implementations tried by the implementer are each caught
  by a test, as are the red team's, except `Environment` mapped to
  another recovery. `main` is
  untouched (the maintainer's decision 1 of 2026-12-01). Not covered:
  a face found by the real model through the loop (the drawn-face
  helper lives in `garim-vision`'s own tests; owed when it has a home
  both crates can use: `a_face_the_real_model_finds_is_covered`);
  `RuntimeError::Environment` (not constructible without `ort`); the
  model's hash check, which ADR-0019 requires and which goes **inside
  the factory, on every build**, in the task that adds `sha2`, so a
  rebuild after a panic is checked as the first build is. Next for
  `main`: the switches and ADR-0007's test, ADR-0018's `harden`,
  ADR-0019's paths and hash.
- **A6 task 3, step B of four: the Media Foundation gate** (2026-12-01).
  On Windows, `crates/garim-capture/src/windows/available.rs` checks
  that `mf.dll`, `mfplat.dll` and `mfreadwrite.dll` load from the system
  directory and hands out a `Ready` token that every backend function
  calling Media Foundation takes. The build scripts of `garim-capture`
  and `garim-app` delay-load `mfplat.dll` (the one library imported so
  far; the other two join in step D with their first import), so a
  system without Media Foundation starts the process and the gate says
  no (ADR-0016, amendment). Shown in the Windows guest: without a
  build script each package's `tests/delay_load.rs` fails ("mfplat.dll
  was loaded at start"), with it the library loads only on the first
  call behind the gate. `SystemCapture` on Windows is still
  `NoBackend`. CI's `windows-latest` test job installs
  `Server-Media-Foundation` first; whether that works on the runner, how
  long it takes and whether it asks for a restart was not knowable
  before the pull request's first run (see the pull request). Known
  until step D: four binaries that make no Media Foundation call print
  the linker's LNK4199 ("/DELAYLOAD ignored; no imports found"), which
  rustc reports as a warning that `-D warnings` does not raise; from
  step D on that warning means a misspelled name and its red team
  checks for it. Not exercised: the windows-rs issue 5442 trap (the
  same library imported under another spelling), which needs a second
  import to exist.
- **Decision of 2026-12-01 on the Linux capture backend.** The
  maintainer chose own V4L2 calls on `uoctl` and `libc` over the
  `linuxvideo` crate ADR-0016 had named (ADR-0016, second amendment):
  the crate cannot give a frame's length or index without a slice or an
  index that panics on a driver's value. The same day the maintainer
  allowed any `sudo` inside the test guests, so the backend can also be
  run against a kernel test camera (`vivid`, `v4l2loopback`) in the
  Linux guest without the maintainer present.
- **P2.2b T1: `garim-app::harden`** (2026-12-01). The start-up calls of
  ADR-0018: Linux `prctl(PR_SET_DUMPABLE, 0)` (release builds) and
  `setrlimit(RLIMIT_CORE, 0)`; macOS the limit; Windows the two error
  mode flags added to the mode already set and
  `WerSetFlags(WER_FAULT_REPORTING_FLAG_NOHEAP)`. It returns a `Report`
  and is not called yet: `main` calls it in T3. `garim-app`'s library
  now denies `unsafe` outside this module. Tested on macOS, in a Linux
  container as a non-root user (debug and release) and in the Windows
  guest; CI's Linux job runs the module's tests once in the release
  profile, the only one that makes the process not dumpable. Owed:
  ADR-0018's second confirmation (a CI job that aborts a child holding a
  marker and searches for it) and its three unverified cases (Windows
  fast-fail with `LocalDumps`/WER, stack memory in a macOS `.ips`
  report, Debian's collectors); the status line when a step fails (T3).
  Not catchable by a test: a failed system call reported as done.
- **A3.2 T1: the cover artwork** (2026-12-01). `assets/covers/`: the
  project's own mask drawing (one grey SVG, recoloured at run time; the
  maintainer asked for a simple drawing, the 3D mask of 4B being the
  main form) and six Noto Emoji SVGs (1f600, 1f602, 1f60e, 1f431,
  1f436, 1f43c; unmodified, Apache-2.0, with the folder's notice and
  the full licence text), each with a 512×512 PNG, and `SOURCES.md`
  with every hash. Nothing reads them yet. Owed before a binary embeds
  them: the release archive must carry the Noto licence files (and
  Pretendard's `OFL.txt`, which it does not carry today either).
- **A6 task 3, step C of four: the Windows sample path** (2026-12-01).
  Under `crates/garim-capture/src/windows/`: a Media Foundation sample
  read in place with its bounds from the lock itself (`sample.rs`),
  the colour range and matrix read from the media type (`types.rs`),
  the capture clock, and the source reader callback (`callback.rs`):
  the next sample requested under the lock the close path takes, a
  re-entry guard, panics caught at the COM boundary, nothing published
  after a loss or a close. Tested in the Windows guest on samples
  built in memory; no device is opened and `SystemCapture` on Windows
  is still `NoBackend`. `windows-core` is a direct dependency
  (ADR-0016, third amendment). Decided here with cited precedent: a
  camera that states no matrix gets the crate's height rule (BT.601 up
  to 576 lines, BT.709 above), as Qt and Microsoft's DXVA2 page, not
  BT.709 always as Chromium and Microsoft's enum page. Not tested: a
  buffer offering `IMF2DBuffer` without `IMF2DBuffer2` (skipped by
  design); a decoder that pads the picture's height (wrong colour, in
  bounds; part 2). Step D (the owner thread, open and close) must make
  the owner thread fail when it cannot enter the multithreaded
  apartment: the callback's `Send`/`Sync` claim rests on it.
- **A flaky property test fixed** (2026-12-01, pull request #68).
  `held_region_contains_the_detected_region_for_every_margin_and_
  predicted_box` failed about once in sixteen CI runs, only for an
  empty generated face box, which has no pixel to cover; the product
  code was right. Follow-up: issue #67 (`Face::first_seen` and
  `FaceTrack::new` accept boxes `Face::update` would ignore).
- **Decisions of 2026-12-01, later the same day.** The 2D mask is a
  simple drawing made by the project's agents, the 3D mask (4B) being
  the main form; the six preset emoji and how artwork is decoded are
  the agents' choice (no decoder dependency was needed). `windows-core`
  is a direct dependency on Windows (ADR-0016, third amendment). The
  release archive is to carry the licence files of bundled assets,
  and CI is to require one aggregate check (`ci-ok`) in place of 14
  names, with text-only pull requests skipping the heavy jobs.
  Independent work runs in parallel, always (`orchestration.md`).
- **Decisions of 2026-12-01 on track A4 and Windows capture** (pull
  request #80 wrote them into the ADRs, the rule and the UI
  specification). M2: option (c), no notice-card window: the
  normal-camera notice is section 4's state and strip plus the tray's
  warning glyph and tooltip (`ui-spec.md` section 6). A4's
  dependencies are approved (ADR-0007, amendment), `Unlicense` for
  `ksni` included; `cfg(target_os)` is allowed in `garim-app`'s
  `platform` module. The artwork A4 needs (tray glyphs, the "not
  running" icon, the first-run illustration) is drawn by the agents as
  simple SVGs, and the wording of the new state rows (M6) is drafted
  by them; both are shown to the maintainer before they merge. The
  Windows source reader keeps its converters on (ADR-0016, amendment).
  The ruleset on `main` requires the one check `ci-ok`; the maintainer
  let the agent make that one switch.

- **A3.2 T2a: the 마스크 and 이모지 covers draw artwork** (2026-12-01).
  `garim-render` fills each region as before and draws the artwork on
  top: a square of the region's longer side, turned by the eye line,
  steadied by a One Euro filter (MediaPipe's formulas and parameters,
  adapted; listed in `THIRD_PARTY.md`) with one state per track,
  cleared on a new capture generation. The mask is tinted with the
  cover colour (grey 128 is the colour; lighter mixes toward white,
  darker toward black). Float arithmetic is limited to basic
  operations and square root, so the exact goldens are identical on
  macOS, Linux (arm64, amd64) and Windows on ARM. Artwork arrives as
  decoded pixels: embedding and decoding the pictures of
  `assets/covers/` is T2b (`garim-app`), which first needs the
  release archive to carry the asset licence files. Provisional
  budgets from a loaded M1: 2 ms for one face, 10 ms for one face
  filling the frame; the target-hardware measurement is https://github.com/ndotcom/garim/issues/71. The
  64-region worst case (about 600 ms) is recorded in #51. Issue #50
  now covers only the user's image as a whole-frame cover.
- **CI: text-only pull requests skip the heavy jobs; one macOS job**
  (2026-12-01, pull requests #70, #79). `scripts/ci_changes.sh`
  decides; `ci-ok` is the one required check. The macOS leg does
  clippy, the tests and the camera extension in about six minutes.
- **The release archive carries bundled assets' licence files**
  (2026-12-01, pull request #76): `scripts/package_asset_licences.sh`,
  `about.hbs`, and a sentence in `licensing.md`.
- **P2.2b, `main`'s first actions, complete** (2026-12-01, pull
  requests #64, #78, #84). `main` sets the two ONNX Runtime switches
  first, then `harden()` (ADR-0018), logging, and `run`. `install`
  finds the runtime library and the model at ADR-0019's places; the
  detector is built only from model bytes whose SHA-256 was verified
  and is loaded from memory. A debug build has `--self-check`. Owed:
  ADR-0018's marker-in-memory CI job and its three unverified cases;
  ADR-0019's check on the built bundle; the emptied-environment proof
  on a release binary. `anyhow` left the workspace (`CLAUDE.md` and
  `rust.md` still name it for binaries).
- **A3.2 T2b: the cover artwork is embedded and decoded once**
  (2026-12-01, pull request #81). `garim-app::artwork` decodes the
  PNG artwork with eframe's own decoder; JPEG pictures are decoded
  with `zune-jpeg` (ADR-0007, amendment; pull request #83, which also
  aligned `rust.md`'s platform sentence with `engineering.md`).
- **A6 Linux, steps (a) and (b)** (2026-12-01 and 2026-12-02, pull
  requests #77, #85). Garim's own V4L2 calls on `uoctl` and `libc`
  (ADR-0016, amendment): nodes are listed (capture nodes only;
  `Permission` when nothing is listed and a node refused access), a
  camera is opened on the capture thread within 10 s and streams
  YUYV; a poll error is decided by one `DQBUF` (`ENODEV` is
  `NotFound`); the device is torn down before the thread parks.
  Proven on the kernel's `vivid` driver in the Linux guest (1280x720
  at 30 fps, 61 frames in each of two two-second rounds, closed and
  opened again). Step (c), Motion-JPEG, is in work; a real camera is
  part 2.
- **A4-1, A4-2, A4-3** (2026-12-02, pull requests #87, #88, #86).
  The state view's strings in English and Korean with the loader
  (`sys-locale` is new; the English wording is a draft the maintainer
  still reads, listed in #87); the settings file (`settings.toml`,
  read per key without failing, written through a temporary file,
  unknown keys kept); the pure decisions on which display and buses a
  Linux session may use.
- **Found for A4-3b (2026-12-02), waiting for the maintainer.**
  ADR-0010 passes the X display on as `unix:N`. libxcb 1.16 and later
  read a value starting `unix:` as a socket path (libxcb commit
  09525553; xcb issue 73), and in the Linux guest (libxcb 1.17, Xvfb
  with TCP off, `strace` on `xdpyinfo`) `unix:99` did not open, `:99`
  and `unix/:99` opened over the Unix socket only, `:98` with no
  socket tried TCP on 127.0.0.1, and `unix/:98` did not. Proposed:
  pass on `unix/:N`. Also read from source: libdbus treats an empty
  session address as unset and looks one up, GLib and zbus fail it;
  `accesskit_unix` 0.24.1 always connects to the session bus first.
- **A status race in tests, not in the product** (2026-12-02, pull
  request #90). The inference thread publishes `capture` and
  `inference` after the pair is in the mailbox, so the status can be
  one update behind `sent`. Requirement on A4-4: the window repaints
  on every status change, and `Status`' doc says so.
- **Test guests** (2026-12-02, pull request #89): privileges inside
  the guests are used without asking (`orchestration.md`). The Linux
  guest has passwordless `sudo`, its user is in group `video`, and
  `xvfb`, `x11-utils` and `strace` are installed.
- **Open for the maintainer (2026-12-02).** The `unix/:N` form above;
  whether the preview may run the camera while only the window is
  open (`ui-spec.md` section 4 says yes, `CLAUDE.md` says Garim wakes
  only while an application reads the virtual camera).
- **Decisions of 2026-12-02.** The X display is passed on as `unix/:N`
  (ADR-0010, amendment). The camera also runs while Garim's own window
  is shown, for the preview, and stops when the window is closed,
  hidden or minimised (`CLAUDE.md`, `ui-spec.md` sections 1 and 4).
  The preview is shown as it is sent, not mirrored.
- **Decisions of 2026-12-02, the window.** Until the tray exists,
  closing the window quits Garim on every system (`ui-spec.md` 4.3).
  The 배경 control is added with the background effect in phase 4; the
  window shows two controls until then (`ui-spec.md` section 4).
  Development runs in lanes, one session each, with a coordinator
  (`orchestration.md`, `docs/lanes.md`).
- **A4-5's design (2026-12-02): shared texts.** ADR-0020 (proposed):
  Garim's own top bar is the window frame. ADR-0012, amendment: how
  fast "the preview is closed" is known. `ui-spec.md`: buttons arrive
  with their screens; the permission panel is worded per system; what
  closing the strip hides; the preview's text equivalent; nine state
  rows whose wording is a draft the maintainer reads. The rows added
  to section 4's table rank as section 3 orders them; the as-is row
  ranks with the existing as-is row.
- **For A4-7 (first run and Help).** It also owns how Garim recovers
  from a camera that could not be opened while the window stays open
  (a retry rule, with precedent). A4-5's loop keeper does not retry by
  itself: the next attempt comes when the window is shown again. Its
  first child process on Linux must not inherit ADR-0010's corrected
  environment unchanged.
- **Accepted by the maintainer on 2026-12-02**: ADR-0020 and the
  wording of the state rows and of the per-system permission panel
  added to `ui-spec.md` that day.
- **Decisions of 2026-12-02, housekeeping.** A session may remove the
  `target` directory of its own merged or abandoned worktree
  (`orchestration.md`, "Lanes"). `scripts/run_spike_s3_linux.sh` may
  require its crash-report flag only while `core_pattern` pipes to
  apport: with a plain file pattern and the core limit at 0 it goes on
  and says that no collector is set; a pipe to any other program is
  still refused (the Linux lane makes the change, with
  `privacy-reviewer`).
- **A4-5 S1: theme and fonts** (2026-12-02, pull request #101). `garim-app::theme` holds the tokens of `design/tokens.json` as committed Rust constants (42 colours for light and dark, nine text styles, spacing, radii, sizes) with a test that fails on any difference from the file; the three Pretendard faces are embedded unmodified and bound to three egui families, no other font registered; `theme::apply` installs both styles, follows the system theme and is light when the system reports none (Linux until the portal read exists). Owed in shared files: `design/tokens.json` names `PretendardVariable.woff2` while three static `.otf` ship; `THIRD_PARTY.md`'s SEED row should also name `crates/garim-app/src/theme/tokens.rs`.
- **Accepted by the maintainer on 2026-12-02**: ADR-0010's two
  amendments (how the start-up check is applied on Linux; one portal
  call for the colour scheme); the wording of the row "Garim stopped
  while an application may still hold an as-is picture" (badge "멈춤");
  `linux-vcam.md` names v4l2loopback's licence as GPL-2.0-or-later.
- **A4-5 S3a: the window's state table** (2026-12-02, pull request #105). `view_model::window_row`/`window_view` replace `state_row`/`state_view`: the state shown is chosen by one total rule table from the picture on screen (its own frame's policy), the last composed frame, the last frame a reader took (kept across loops), the loop's liveness, the readers and the virtual camera's session. A bare face that is on screen or may be held by a reader is always warned and never green; a preview is asked for only for a live loop; the rows `ui-spec.md` section 4 gained have their content and strings (26 English strings are drafts the maintainer still reads, listed in #105); notice strips can be closed for one occurrence. An exhaustive test runs 171,072 fact combinations against a separate oracle. Nothing calls it until the main view lands.
- **A4-4: liveness and the preview hand-off** (2026-12-02, pull
  request #97). The output thread copies each composed frame into one
  of three recycled pictures for a reader the window holds; a preview
  can only be made from an output frame. `Status` gains `composed` and
  `composed_frames`; `view_model` tells a stuck loop from them (1 s).
  The copy costs about 0.2 ms at 1280x720 on a loaded M1 (provisional).
- **A6 Linux, step (c): Motion-JPEG** (2026-12-02, pull request #95),
  the last step of part 1. Frames get the `AVI1` marker and are decoded
  by `zune-jpeg` in strict mode; the picture buffer is cleared before
  every decode, after a review reproduced rows of an earlier frame
  inside a new one. Not proven on a device (`vivid` offers no
  Motion-JPEG); the benchmark is issue #94.
- **Where each lane stands (2026-12-02, evening).** Windows: B2's
  spike, part 2, measured on a branch that is not merged. Linux: A4-3b
  (the start-up environment) and B3's spike in review; the real-camera
  switch in `spike_s3` designed. UI: A4-5's steps S1 and S3a merged,
  the loop keeper in review, the shell waits for A4-3b. Coordinator:
  the macOS spike script's switch waits for the Linux lane's; the real
  loop source and the scenarios through the loop wait for the loop
  keeper; the macOS sink ownership rule (ADR-0011) waits for
  measurements on the installed extension (hands-on).
- **Not yet proven on macOS, and it blocks lane B's exit there**: the
  driver test "a format chosen by the consumer". The behaviour exists
  (one format; a request is logged and ignored), but only a reader
  against the running extension can show it: a hands-on row.
- **The camera switch in the macOS spike script** (2026-12-02).
  `scripts/run_spike_s3.sh`'s `case`, `watch` and `system-rate` refuse
  first of all unless `GARIM_OPEN_REAL_CAMERA` holds its exact value;
  the script never sets it; `list` is not gated. A test with stubs
  (no camera) runs in the macOS CI job and keeps the value equal to
  the example's. The spike's counters property, feeding modes and test
  picture in `platform/macos` (ADR-0011: "do not ship"; they left the
  extension in pull request #498, 2026-12-08, see below) stay until the
  Rust host replaces the container app, because the hands-on
  measurements still use them.
- **B3's spike, tools** (2026-12-02, pull request #106). `spike_b3` (an example of `garim-vcam`, Linux only) feeds a `v4l2loopback` device with a drawn test picture through Garim's own V4L2 calls and prints the module's client-usage events; `platform/linux/spike/reader.html` reads the device in a browser and logs numbers only; `colours.py` holds the colour tables. No measurement yet: the guest runs come next and feed ADR-0022. A throwaway CI run showed that a hosted `ubuntu-24.04` runner loads the packaged module 0.12.7 (run 46579714512), so a CI job for the device tests is possible; 0.12.7 has no usage event.
- **The camera switch in the tools** (2026-12-02, pull request #108). `spike_s3`'s `open` and `watch` refuse, before any call into the capture backend, unless `GARIM_OPEN_REAL_CAMERA` holds its exact value; `list` is not gated; the Linux runner's `case` and `system-rate` refuse the same way and never set the variable. Checked in the Linux guest on `vivid` under `strace`: a refused command opens no `/dev/video*`. Still open: the Linux runner's `case` mode cannot measure until it is rewritten for the capture trait (with the crash-report guard change of #102); the macOS and Windows runners' `system-rate` modes are not gated.
- **A4-5 S2b-1: the loop keeper** (2026-12-02, pull request #110). `garim-app::keeper` is the thread that owns the frame loop for the window. The window reports each full UI pass (`shown`, a one-second lease, because a minimise is not reported on macOS and Wayland) or `not_shown`, and reads a copy (`view`, `take_preview`); none of its calls waits behind a start, a stop or a join, and dropping the keeper never joins. The camera runs while the window counts as shown or a reader keeps the loop; at a stop the keeper drops the camera handle before it joins the loop (ADR-0012 rule 3). No retry by itself (A4-7 owns recovery). `LoopView::published` keeps the policy of the last frame the transport accepted across loops. In `pipeline/`: each `PreviewImage` carries its own frame's policy; `PreviewStop`; `StatusHandle`.
- **A4-3b: the start-up environment on Linux** (2026-12-02, pull request #109). On Linux the app settles its environment at start-up as ADR-0010's amendment describes. The first process image decides which X display and buses its libraries may see, asks `org.a11y.Bus` for its address over the validated session bus (zbus, a wait of 5 s on its own thread), and starts itself again once with the corrected environment and a marker holding its pid; the second image checks that it holds exactly that environment and otherwise exits 1. `platform::settle_start_environment()` returns `Settled` (which only that module can build, for the window to require), `NoLocalDisplay` or `Failed`; `start::run` exits 1 on `Failed`. Measured in the Linux guest on the built binary with hostile inherited variables: one restart, every governed variable as the table says, one close-on-exec Unix socket to the session bus, no IP socket, the accessibility bus found.
- **Lane B2's spike, part 2** (2026-12-02; branch `spike/vcam-win-part2` at 173192e, measuring code that is not merged). In the Windows 11 on ARM guest (build 26300, over SSH: session 0, nobody logged on, the session's processes inside OpenSSH's job; Edge 158 and Firefox 160 ARM64 headless; unsigned binaries; Smart App Control state 2 before and after):
  - ADR-0009 item 1: a code-free Arm64X forwarder in front of a plain ARM64 and a plain x64 DLL loads from an ARM64 and from an x64 process and, registered by hand, is read by the ARM64 and x64 test programs and by Edge. Its target registers its own path, so a forwarder cannot register itself. Both forms work, so the merged image is used, as the ADR says.
  - ADR-0009 item 2: with a plain ARM64 DLL and a plain x64 DLL under two CLSIDs, the ARM64 and x64 test programs, Edge and Firefox each list both cameras and can open only the one of their own architecture (`0x800700C1`; "Could not start video source"). So a second CLSID is out and Arm64X stays. Zoom and Teams were not run.
  - ADR-0012 rule 2, a helper started detached from inside the reader (a stub that reports its job and token through its exit code): it starts from the test program as ARM64, x64 (emulated, through the Arm64X DLL) and x86, from Edge's capture process and from Firefox, with the reader's integrity level and token. Started plainly it stays in the reader's job. Asked to break away it leaves the job wherever the job allows it; a job that forbids it refuses the start with error 5, and a plain start then works. Asking only when the job kills on close and allows breakaway (Firefox's own rule) left the helper in a job when the reader was Firefox. A killed reader takes the helper along only when both sit in a kill-on-close job the helper could not leave. The start cost 1 to 48 ms; the first start of the x86 helper 3.1 s.
  - Defender (real-time on) recorded no detection and Code Integrity no event; in evaluation mode Smart App Control logs none, so that says nothing about it. No crash report.
  - Not measured: a low-integrity reader (over SSH a low-integrity process may not create a window, so COM's apartment-threaded start fails with access denied; a constructed low token itself works), an AppContainer reader, a reader on a logged-on desktop, a UAC-filtered token (`runas /trustlevel` kept high integrity and an S4U task at least privilege ran elevated; the medium rows use a constructed token: restricted, Administrators deny-only, label lowered), Zoom and Teams. These wait for the hands-on session, which builds from the branch.
- **Decisions of 2026-12-02, phase 2.** Which camera: the system's
  default camera where the system names one, else the first listed,
  never Garim Camera, until the camera picker exists. Where no virtual
  camera exists (the extension missing or not approved; Windows and
  Linux before their drivers) the loop still composes and shows the
  preview, and nothing leaves the process (ADR-0023, reserved). The
  roadmap's "profile" and "low light" sequences are sequences of
  detector behaviour (misses within and beyond the grace period;
  jittered boxes and intermittent misses): they test the policy and
  the loop under an unreliable detector, not the detector's accuracy.
- **Found, not yet reproduced: issue #112.** With more faces than
  `MAX_FACES` the tracker errors before the policy sees the frame, so
  the policy's neutral window after a refused crowd frame may not open
  in the loop. The scenario test (P2.3b) runs it and reports.
- **B3's spike, results** (2026-12-02; Ubuntu 26.04 aarch64 guest, v4l2loopback 0.15.3, headless Chromium 158 and Firefox 154). A loopback device fed from Rust with `write()` at 1280x720 is listed and read by both browsers at 30 frames per second in YUYV and in I420, colours as BT.601 limited range. With no writer process there is no usable camera at all. One consumer at a time: a second reader fails to start. When the writer is killed or hangs, a reader gets the module's timeout image within the timeout (0.3 s at 333 ms) if `timeout` and an image are set; without a timeout Firefox keeps the last real frame and, with `sustain_framerate`, both browsers get it repeated without end. A second writer taking over under a streaming reader restores the picture within a frame. The usage event arrives under two ids on Ubuntu, with a reader's start, stop and death, and not on enumeration. A user in group `video` creates devices and sets controls without root; loading the module needs root. PipeWire lists no node for the device. A hosted `ubuntu-24.04` runner loads the packaged 0.12.7. Not run: suspend (the guest has no wake alarm), Zoom, modules before 0.15.
- **Lane B2's spike, part 2, one more row** (2026-12-02, measured for ADR-0021; belongs under the part 2 entry). Named objects made with default security, opened from other integrity levels (same guest, over SSH; readers at medium and low through the constructed token): a section made by a medium-integrity process is opened for reading at high, medium and low integrity and for writing at medium and high only; its event is refused to a low-integrity process. Made by a high-integrity process, the section is readable at all three levels and writable only at high, and the event is refused at medium and low. So the transport sets explicit security descriptors (ADR-0021).
- **A4-5 S2a-1: the start path** (2026-12-02, pull request #113). `start::run` takes the window opener and a writer; with no argument it calls the opener only for `StartEnvironment::Settled` (still a placeholder that logs and exits 0), and with no local display or a failed start it writes one localised line to standard error and exits 1 (ADR-0010's "exits with a message"); `--self-check` and usage errors are unchanged. `platform::SYSTEM` names the build's system for layout and wording. `i18n::Strings` loads `state.ftl` and the new `start.ftl`, checks each against its id list, and passes `$system` to every message; the camera-permission panel is worded per system. Behaviour change: on Linux, starting Garim with no argument and no local display exits 1 with the line, where it exited 0 before. Drafts the maintainer still reads: the two start lines (Korean and English) and the English permission wording, listed in #113.
- **ADR-0021 accepted** (2026-12-02): the Windows transport is a
  read-only shared section of three frame slots that the filter polls,
  with a table of readers. Accepting it approves `cbindgen` (MPL-2.0)
  as a pinned build tool that no crate depends on, and amends
  `windows-dshow.md`, ADR-0002 and ADR-0010's virtual camera row. Its
  provisional points (how the host is started, the access
  measurements, three slots) are confirmed in the hands-on session.
- **ADR-0022 accepted** (2026-12-02, pull request #115). The Linux virtual camera: the host writes a `v4l2loopback` device with Garim's own V4L2 calls, one whole frame per `write`, YUYV at 1280x720 in BT.601 limited range, the format fixed for the life of the device; the module's timeout image at 333 ms is the placeholder (`sustain_framerate` stays off), so a killed, hung or stalled host is replaced by the kernel module itself; a small per-user helper (`garim-camera-helper`, in `platform/linux/`) holds the device while the host is not running, shows the "Garim is not running" picture through that image and starts the host on the module's usage event, so "always listed" (ADR-0012) means "while the helper runs" on Linux; one consumer at a time; the minimum module is 0.15.0 and there is no `inotify` or `/proc` fallback for wake-up; the module is loaded only by the user's action (the command shown, `pkexec modprobe` offered on a click), and the helper creates Garim's own device through the control device without root; the backend lives in `crates/garim-vcam/src/linux/`, with `uoctl` and `libc` as its Linux-only dependencies; the device tests get a hosted CI job that builds the module from an upstream 0.15 tag; a PipeWire `Video/Source` node stays a later, separate transport. Lane B3's backend may start.
- **The Linux start-up tests end in a usage error** (2026-12-02, pull request #120). The tests in `crates/garim-app/tests/linux_start_environment.rs` that prove the Linux restart now end in a usage error (`--self-check --garim-test-unknown`, exit 2) instead of an idle start, so no window mode is reached once the window shell opens a window on an idle settled start.
- **ADR-0021 and ADR-0022 accepted** (2026-12-02, pull requests #121, #115): the Windows and the Linux virtual camera transports.
- **A4-5 S3b: the main view** (2026-12-02, pull request #118). `garim-app::window` has `picture` (`PreviewTexture`: one egui texture from a `PreviewImage`, one reused image buffer), `pass` (`Preview::pass` per full UI pass: tells the keeper the window is shown, adopts the loop's reader, clears the picture when the loop is not live or changed, on the first pass and after a gap of more than a second by either clock, takes the newest picture and picks the state table's view for the policy of the very texture it returns) and `main_view` (the 16:9 frame, the solid badge, the strip that grows inside the frame and is never cut, the permission panel; the frame is an image node labelled by the badge and strip, the badge a polite live status node). Nothing in the binary calls them yet. It also fixed a test of #110 that failed by timing about once in a hundred runs (`a_status_handle_outlives_its_pipeline`).
- **The system theme on Linux** (2026-12-02, pull request #122). `platform::system_theme(&Settled) -> Scheme` in `garim-app` reads the system's colour scheme once per process; on Linux it is the one portal call of ADR-0010's amendment (`ReadOne` on `org.freedesktop.portal.Settings` for `org.freedesktop.appearance` `color-scheme`, the deprecated `Read` only when `ReadOne` is an unknown method) over the session bus the start-up settle permitted, bounded at 5 s; `Light` on every failure, for "no preference", and off Linux. Measured in the guest's GNOME session: 6 to 35 ms warm; 1.5 s with the portal stopped first; once 4.3 s right after a heavy build; one `AF_UNIX` socket and no IP socket. The maintainer decided (2026-12-02) that the read stays blocking before the window opens, as Qt does it, rather than opening light and switching.
- **Decisions of 2026-12-02, evening.** ADR-0022 corrected: the
  module's usage event is the transport's reader signal, not the
  monitor of other cameras, which is decided later for Linux. The
  window gains a row for a Garim Camera that is listed but cannot be
  fed: yellow "연결 안 됨" with the live picture (`ui-spec.md` section 4;
  ADR-0023, in design). The Linux theme read stays blocking before the
  window opens.
- **The USB camera is passed to a guest by a rule in the guest's
  `.vmx`** (`usb.autoConnect.device0`), applied at the guest's start:
  `vmrun` cannot attach a USB device to a running guest. First used
  for the Linux guest on 2026-12-02.
- **Two tests that failed by timing are fixed** (2026-12-02, pull requests #118, #125). `a_status_handle_outlives_its_pipeline` waited on the wrong moment. Tests in `garim-app` that assert on log lines now capture through one test-only helper (`garim-app::test_log`): one `fmt` subscriber installed once for the test process, each thread's lines kept in that thread's buffer; `settings::tests::an_oversized_file_gives_defaults` had failed in about 7 of 30 runs of plain `cargo test` since #88 (tracing-core decides once per process whether a callsite is enabled). The same exposure in `garim-capture`'s `teardown.rs` is issue #119.
- **The named scenarios run through the whole loop** (2026-12-02, pull request #123): 15 scenarios, each under every face-lost setting and margin, through a real `Pipeline` with the real tracker, judged by garim-core's ledger; three scenarios new (`profile`, `low_light`, `fast_motion`). `crowd_above_the_limit` fails through the loop and is left out until issue #112 is fixed.
- **Linux capture, part 2, the rows that need no hand** (2026-12-02; the C922 through VMware's USB pass-through into the Linux guest; counts, timings and error kinds only). One device listed, the metadata node left out. Motion-JPEG chosen and decoded at 1280x720 (30 and 60) and 1920x1080; YUYV chosen at 640x480; a size not offered refused before any stream; open 0.3 to 0.5 s, first frame 0.13 to 0.14 s, close 0.25 s. Frame pacing is NOT proven on this path: the system's own reader gets a quarter (YUYV) to a half (Motion-JPEG) of the nominal rate through the pass-through; truncated Motion-JPEG frames the driver does not flag arrive now and then and are skipped by the decoder as designed (33 to 98 of about 350 per run); one YUYV run ended in `Timeout` (`Retry`) after a 2 s gap. Open: unplug, a camera held by another program, sleep, pacing on real hardware; a counter per refusal kind is issue #127.
- **The Linux runner of `spike_s3` rewritten** (2026-12-02, pull request #126). `scripts/run_spike_s3_linux.sh` runs the capture trait's example: `list`, `case <n> <size> <fps|max>`, a new `watch` (the example in the background with the caller's input, its PID given to the in-use probe, one report on `quit` or on a signal), `system-rate` unchanged; the crash guard follows the decision of 2026-12-02 (the flag only while `core_pattern` pipes to apport; any other pipe or a socket pattern refused either way; a file pattern needs no flag), and `core_pattern` is compared after each run. `scripts/test_run_spike_s3_linux.sh` tests the output-reading helpers, the `case` readings and the guard's table on fixture text. Proved in the guest on `vivid` and on the C922.
- **For B3-3 (the Linux helper), from B3-1's design reviews** (2026-12-02): the v4l2loopback timeout-image load must not assume 4K pages (the module rounds its buffer to whole pages; 16K and 64K arm64 kernels give a longer buffer); the device's colourspace is whatever its first setter at that size asked (the module does not update it when only the colourspace differs), so the helper asks for the same one as the host.
- **CI runs the Linux runner's own tests** (2026-12-02, pull request #129): `scripts/test_run_spike_s3_linux.sh` in the Linux rows of the test job, so the runner's output readers and its crash-guard table are checked on every code change.
- **Windows capture, part 2, the rows that need no hand** (2026-12-02; `origin/main` at 89af11e, the example `spike_s3` built in the Windows 11 on ARM guest, a Logitech C922 passed through by VMware's USB rule, nobody logged on; `GARIM_OPEN_REAL_CAMERA` set on each run's own process only; counts, timings, types and error kinds, no frame looked at or stored). `list` names the camera in 1.8 ms and needs no variable; `open` without the variable refuses with exit 2. With it, the Media Foundation backend opened, read 300 frames and closed, exit 0, five times: 1280x720 at 30 (twice), 640x480 at 30, 1920x1080 at 30 and 1280x720 at `max` (60 per second). Open took 1.2 s the first time and 0.09 to 0.12 s afterwards; the first frame 0.28 to 0.82 s; close 0.32 to 0.41 s. The median interval was 32.0 ms at 30 and 16.2 ms at 60, the worst single interval 49 to 437 ms (pacing through a USB pass-through is not the backend's). In every run the active format was NV12 at the size and rate asked, with no generation change, no pool or late drop and nothing refused; the camera was listed and opened again at once after each close. No TCP or UDP endpoint belonged to the process while it streamed, no file appeared in the temp directory or the workspace, no crash dump, no process left. Not shown: the Motion-JPEG route (the system offered this camera as NV12 at every size and rate tried); which native types were offered; whether `formats()` lights the lamp. Still for the maintainer's session: unplugging while open, a second program holding the camera, sleep and wake, Windows N, a driver that never flushes. Guest change: `usb.autoConnect.device0 = "0x046d:0x085c"` in the guest's `.vmx` and one restart.
- **The window opens** (2026-12-02, pull request #131, A4-5 step S2a-2). `garim-app` with no argument opens Garim's window on every system: the frame of ADR-0020 (macOS: the system's buttons in a full-size content view, content after a 92-point inset; Windows and Linux: undecorated, transparent, a 12-point rounded fill, own close button, top and bottom resize zones), the top bar with the app name, and the eframe app, which runs the preview's pass only on a full pass and paints from that pass, ends the demand when the system reports the window not visible, and quits on close. No camera loop is wired yet, so the binary shows "멈춤"; `cargo run -p garim-app --example fake_video` shows the window on synthetic video. Seen on the Mac only; ADR-0020's table lists what waits for the guests and for a hand on the mouse. A4-5's steps S1, S2a, S2b, S3 are merged (#101, #105, #110, #113, #118, #131); S4 (the two controls) comes after the tray. The window's application id is `me.netwalk.garim`.
- **The Windows spike runner refuses to open a camera without the switch** (2026-12-02, pull request #128): `scripts/run_spike_s3_windows.ps1` and a checked-in test script; proved in the guest (41 checks, six mutants). This replaces the earlier line that named the Windows runner's `system-rate` as ungated.
- **The window in the Linux guest** (2026-12-02, `fake_video` on main at e0c3ebd; Ubuntu 26.04 aarch64, GNOME on Wayland; X11 rows through the session's XWayland; synthetic video). Wayland: starts and the loop runs (`Neutral`, then `Covered`); nothing could be seen or clicked from outside the session (the shell refuses screenshots and input), so every visual and pointer row on Wayland is for a hands-on session; with the screen locked the loop stopped by itself 1.4 s after start. X11: the window opens at 420x588, 32-bit, undecorated, and mutter adds no decorations; it draws (top bar, preview with its badge and the cover, body); the corner pixels are unpainted (transparent); a move request is honoured; the width is fixed at 420 and the height resizes; minimise stops the loop 296 ms after the request and restore brings it back in 0.2 s. Not done: a real pointer drag, pointer resize, the close button, the move shortcut. A foreign destroy of the X window makes winit 0.30.13 panic (`x11/window.rs:1200`), after which the process ends (not the close button's path). Guest changes: `gnome-screenshot`, `xdotool`, `x11-utils`, `imagemagick` installed; the session unlocked for the runs.
- **The capture crate's warning count survives parallel tests** (2026-12-02, pull request #130, issue #119): the macOS test that counts warnings uses a test-only helper with one subscriber for the process and a counter per thread, the pattern of `garim-app::test_log`.
- **Decisions of 2026-12-02, night** (all as recommended). ADR-0004 amended: after a tracker error neutral frames continue for one grace period (issue #112). On Linux the timeout image is the neutral frame until the "Garim is not running" drawing exists (ADR-0022). ADR-0008 records the diagnostic counters beside the capture trait, with two new ones (issue #127, pull request #132). `Unlicense` joins `deny.toml`'s allow list when the tray's `ksni` dependency lands (ADR-0007's amendment of 2026-12-01; tray-icon 0.27 without defaults, `ksni` 0.3.8). One instance per user is guarded by a lock on an empty file in the configuration directory; a second launch says so and exits; bringing the first window forward is a later task (ADR-0010). The tray shows the Camera glyph while a bare face is being sent (ui-spec section 3). ADR-0021 gains the rule for a scan that comes late.
- **For the hands-on sessions, added 2026-12-02.** Windows: the Motion-JPEG route (the system offered the C922 as NV12 everywhere). Any system: a dim room with a real camera (the provisional 167 ms capture timeout against a camera that falls below 6 fps). macOS: whether approving the camera extension raises a device-list event for a running process; whether a Mac whose only camera is external lists it before camera permission is granted; whether the 5 s backstop notices a dead device id; saved window state for the bundled app. Windows and Linux: the window rows that need a pointer (ADR-0020's table).
- **The window in the Windows guest: not judged yet** (2026-12-02, `fake_video` on main at 30b8c72, run over SSH: session 0, nobody logged on). The window does not open there: no desktop composition (`Setting transparent window is failed`, 0x80263001) and the system's software OpenGL 1.1 (`egui_glow requires opengl 2.0+`); one error line, exit 1, nothing left behind. That says nothing about a logged-on desktop. All of ADR-0020's Windows column is for a hands-on session, and its first row is new: does the guest's logged-on desktop open the window at all. A risk named by the UI lane, not a proposal: a Windows session without OpenGL 2.0 (a virtual machine without a 3D driver, some remote sessions) cannot open Garim's window with the glow backend; if that turns out to matter, the renderer needs a decision with precedent.
- **A counter per refusal kind in the capture diagnostics** (2026-12-02, pull request #132, issue #127). `Diagnostics` has `flagged` (buffers the system marked as damaged) and `undecoded` (compressed frames the decoder refused); the Linux backend counts each skipped frame once, by the first check it fails (the driver's flag, the length, the decode), where it had put all of them into `out_of_bounds`; macOS and Windows report 0 for the two new counters; `spike_s3` prints `refused_flagged=` and `refused_undecoded=`. Which frames are skipped or published is unchanged (ADR-0008's record).
- **The window follows the Linux desktop's light or dark setting** (2026-12-02, pull request #134): the opener asks `platform::system_theme` once before the window opens and passes it as the theme egui uses when the system reports none (`theme::apply(ctx, fallback)`, `Parts::fallback_theme`); macOS and Windows keep following the system's own report. Not yet seen in the Linux guest.
- **`Unlicense` is an allowed licence** (2026-12-02, pull request #139): `deny.toml`'s allow list and `about.toml`'s accepted list, ahead of the tray's `ksni` dependency (ADR-0007). The six crates already licensed `Unlicense OR MIT` stay listed under MIT in the release bundle.
- **The tray's state model** (2026-12-02, pull request #140, A4-8 step T2): `view_model/tray.rs` has `tray_view(facts, wanted)` with the seven-row order of ui-spec section 3, `quit_allowed` and `close_action`; `i18n/*/tray.ftl`. Nothing calls it until the run-time step. Recorded with it for lane B3: Quit with an unknown reader count rests on the driver showing its own "not running" picture, so B3 is accepted only with the guest tests that a reader gets the timeout image after the host exits, is killed or hangs.
- **A finding in v4l2loopback: a reader can be handed a buffer nobody wrote** (2026-12-02, the Linux guest, module 0.15.3, 5 of 5 runs; cause read in the module's source at v0.15.4). After the last opener closes, the module frees its frame buffers; the next writer's `S_FMT` allocates new ones without clearing them (`allocate_buffers`: "FIXME: set buffers to 0") while the write position is kept, so a reader that starts right after the new writer's first frame can get one frame the writer never wrote. The guest's kernel zeroes new pages (`CONFIG_INIT_ON_ALLOC_DEFAULT_ON=y`), so it was zeros there; on a kernel without that option it is whatever the reused pages held. A fresh device's first take is the same. Garim's answer (lane B3, in design): a take ends by writing the placeholder 32 times, the module's maximum buffer count, before any real frame, so every buffer a reader can get was written by Garim; device row `the_first_frames_after_a_take_are_never_unwritten`. B3-3's helper must prime too (ADR-0022's helper paragraph gains a sentence). Whether to report it to the module's project is the maintainer's decision.
- **B2-1, the Windows transport's layout** (2026-12-02, pull request #138): `garim-vcam` has `windows::layout`, pure and compiled on every system: ADR-0021's four `repr(C)` structs with every size and offset as a constant tied to them by assertions (frames header and slot header 64 bytes, a slot 3 686 464, the frames section 11 059 456; readers header 32, record 8, readers section 288), and the rules the host runs over copies of shared memory: writing and checking a header (ten identity fields, named in order), the slot and sequence values of a write, and the scan of the readers table with the late-scan rule. The filter's header `platform/windows/src/garim_transport.h` is generated from that one file by `cbindgen` 0.29.4, formatted with clang-format 19.1.5, checked in, and regenerated and compared in CI; its `static_assert`s pass under MSVC as ARM64, x64 and x86. `fuzz/` exists (ADR-0014) with two targets over these rules; the CI job found a planted bug on Linux x64 within its ten seconds (run 46627672398) before the bug was reverted; `cargo deny` also runs over `fuzz/`. Not here: any named object, mapping or Windows call (B2-2), the filter's reading (B2-3). For B2-3: the filter closes `Readers` and `Wake` whenever it closes `Frames`.
- **Decisions of 2026-12-02, late** (all as recommended). ADR-0023 accepted (the loop composes and previews where no virtual camera is fed; `SystemCamera`; the session values "not started" and "not feeding"; the start tried once per pass; `garim-app`'s `source`), with one sentence in the ADR counting as the record for items that are `pub` for integration tests. ADR-0017 amended (`capture_now`, the default device). ADR-0021 amended (`windows` for `garim-vcam`; the instance check is ADR-0010's lock file; a host below medium integrity is refused by the transport too; the filter closes all three objects together; the late-scan sentence holds while the host scans about once a second). The `deny.toml` exception for `libfuzzer-sys` (NCSA) confirmed. v4l2loopback's unwritten buffers: Garim keeps `write`, reads the device's buffer count and primes every buffer at a take, states the residual window in ADR-0022, and the fault is reported to the module's project (the maintainer sends or approves the report). The tray: ui-spec section 3's decision table; a refused Quit says why in a dialog inside the window (section 5); the macOS accessible-name gap recorded (section 8); the Windows taskbar's light or dark read from one registry value, a fourth `unsafe` exception in `rust.md`. `licensing.md` names Unlicense.
- **For the hands-on sessions, added 2026-12-02, late.** macOS: App Nap with the window hidden, a meeting app reading and another app in front (Activity Monitor's App Nap column, `pmset -g assertions`, output frame intervals, with and without an activity assertion; the lifecycle phase's input). Linux, Wayland and X11: whether the dark window's body is painted black or left transparent.
- **One Garim runs per user** (2026-12-02, pull request #143; ADR-0012 rule 2, ADR-0010's lock-file row). A window start takes an exclusive lock (std's `File::try_lock`) on the empty file `garim.lock` beside the settings file, after the start environment has settled and before the window opens, and holds it while the window runs; a second start says "가림이 이미 실행 중이에요." and exits 0; a lock that cannot be tried says so and exits 1; neither opens a window (`instance.rs`; `start::run` takes `lock` between `open_window` and `messages`). Seen in CI on Windows: the lock is exclusive against other handles. Known: a second start with no console does nothing visible (bringing the first window forward is a later task with its own ADR-0010 row); a system with no configuration directory no longer starts; every way of starting the loop must take this lock, the later start by a reader included; anything that clears the configuration directory must leave `garim.lock` alone while Garim runs.
- **The Windows spike runner's `case` is usable again** (2026-12-02, pull request #150): `scripts/run_spike_s3_windows.ps1` takes `case <width>x<height> <fps|max>` as the Linux runner does and reads the example's present lines; a new `scripts/test_run_spike_s3_windows_case.ps1` tests its reading without a camera. Proved in the guest (the new test, the gate test, nine mutants) and by two runs on the C922 (`1280x720 30`: 300 frames at a 31.98 ms median; `1280x720 max`: 60 per second at 16.54 ms). The in-use probe does see the capture trait's Media Foundation reader while it streams. A `watch` mode on Windows waits for the hands-on session.
- **The capture clock and the default device** (2026-12-02, pull request #149, P2.3 T2; ADR-0017's amendment): `garim_capture::capture_now()` on every system is the reading each backend stamps its frames with (confirmed by reading on all three: no frame is stamped from the system's own buffer timestamp); `Capture::default_device` is the first camera listed; on macOS the listing leaves Garim Camera out, on Linux and Windows that is issue #148.
- **For ADR-0021's "Not verified" list, measured in the Windows guest by lane B2 (2026-12-02; elevated, session 0; medium and low by a thread impersonating a lowered copy of the token).** Verified and to be struck from the list: the explicit descriptors from an elevated host (created and read back: owner the user, protected DACL, medium no-write-up label); the owner-rights entry (the user's own open for writing is refused); the owner read back from an elevated host. A create on a taken name returns 5 (access denied) when the existing object carries Garim's descriptor, 6 (invalid handle) when an object of another kind holds the name, 183 (already exists) when the existing object has an open descriptor: all three mean "taken". A low-integrity creator asking for a medium label gets 1314. A medium reader reads `Frames`, cannot map it for writing, claims a record and sets `Wake`; a low reader reads `Frames` and can write nothing. The label reads back with the auto-inherited flag (`S:AI(ML;;NW;;;ME)`). The slot write costs about 5.3 ms a frame in the guest (a virtual machine, composing the neutral frame included; not a reference machine).
- **Decisions of 2026-12-02, last.** The tray's four glyphs approved (#141). ADR-0022: the writer primes every buffer at each take and clears `keep_format`; the helper keeps a descriptor on the device for its whole life; the residue of the module's uncleared buffers is stated as a "Bad" consequence; writing through mapped buffers is lane B3's next step (the text is filed when its red team has closed). ADR-0021: `Readers` and `Wake` carry an owner-rights entry and grant SYSTEM; "below medium" is judged on the effective token. The report to the v4l2loopback project is approved in wording; its final text, with the direct-mapping paragraph, is shown to the maintainer before it is posted.
- **Order in phase 2, corrected 2026-12-02.** The real loop source (T3) merges after the window's row for "Garim Camera cannot be fed" (issue #145): since T1a the session reads "not feeding" for the whole of a transport's start (milliseconds; 57 to 174 ms for a process's first Core Media I/O call), which the interim mapping would draw as the stopped row at every launch. The pipeline's status gains `transport_start` so that the row can tell a start in flight from a failed one.
- **macOS has a tray** (2026-12-02, pull request #153, A4-8 step T3; the glyphs #141). A menu-bar status item (tray-icon 0.27, a template image at 16 pt from the 32 px glyph render) whose glyph, tooltip and first menu line show the state (`tray_view`), with 가림 열기 and 가림 종료; closing the window hides it when a tray exists and ends the camera's demand in the same pass; the tray is kept current every 500 ms while the window is not drawn; the tray's Quit is refused while an application is known to read Garim Camera, the window coming forward with the reason in a dialog. `tray-icon` is built without its default features (28 packages of the GTK tree left `Cargo.lock`; `ksni` 0.3.8, `arc-swap`, `crossbeam-queue`, `task-local` entered). No tray on Windows or Linux yet: closing still quits there. Known: on macOS the reader count is unknown today, so Quit always goes ahead in practice; hidden to the tray Garim does not yet start for a meeting app; a status item that does not fit the menu bar is hidden by the system with no signal. A4-8's steps T0 to T3 are merged (#143, #141, #140, #153); left: the Windows tray, the Linux tray with the tray-host check, single-instance activation.
- **For the hands-on sessions, added 2026-12-02 (the macOS tray, nobody has seen it).** The status item's icon and tint in a light and a dark menu bar, its size, the menu, hide on close and restore, Quit, a Dock click while hidden, minimise, App Nap.
- **For lane B3-3 (the Linux helper), from the coordinator (2026-12-02).** With the helper, "the helper holds the device and nobody reads" is the resting state and must not read as a failed start: the transport tells Garim's helper from a foreign writer; in the helper-held state `start()` answers `Ok` without taking the device, readers are `Known(0)`, and the session is one the window draws as resting (`Owner` with `Known(0)` already does, by the UI lane's reading of its rows); when a reader arrives the host's next `start()` takes the device, primes, and the neutral frame goes first. The helper needs a documented way to stop, and uninstall stops it first (the module cannot be unloaded while it holds the device).
- **The uncleared frame buffers are reported to the v4l2loopback project** (2026-12-02): https://github.com/v4l2loopback/v4l2loopback/issues/678 (the maintainer's decision to post it on GitHub; the approved text; the proposed fix is `vzalloc` at allocation). ADR-0022's "the report to its project is the maintainer's to send" is to read "reported, issue 678" in the next docs change.
- **The pipeline's status names a failed transport start** (2026-12-02, pull request #156): `Status::transport_start`, for the window's row of issue #145 to tell a start in flight from a failed one.
- **ADR-0022 records the module's uncleared frame buffers** (2026-12-02, pull request #155): every take clears `keep_format` and primes every buffer; the helper keeps a descriptor on the device; the residue is stated as a "Bad" consequence; writing through mapped buffers is lane B3's next step. For the module's source, its GitHub repository is the reference (main at 480d12b1 on 2026-11-22; the GitLab copy is five months behind).
- **Sharing the Mac** (2026-12-02): a lane's build container is given a processor limit, and a heavy run is announced when another lane has a guest run planned; an unlimited container starved the Windows guest until SSH dropped (load near 50).
- **B2-2, the host's Windows transport** (2026-12-02, pull request #159). `garim-vcam` has `SectionCamera`, Windows' `SystemCamera` (ADR-0023): it creates ADR-0021's three named objects with their descriptors (owner the user; the user, SYSTEM and owner rights; medium no-write-up label), writes finished frames into the three-slot section under the sequence rule with a fence after the odd store, counts readers from the table on a worker thread (first scan at once, then on `Wake` or each second), refuses to start below medium integrity, never waits in `start` (one real try a second; a held name reads `NotFeeding`, then `NotOwner` after two seconds), and allocates nothing per frame. Shown in tests at medium and low integrity with privileges dropped, in the guest and on both GitHub Windows runners. `fuzz/Cargo.lock` regenerated for the `windows` entries. Not yet: the session never reads `Owner` or `DriverAbsent` on Windows (issue #158, with the filter); nothing reads the section until B2-3; `section_host` has not run against a filter.
- **The window says "연결 안 됨" when Garim Camera cannot be fed** (2026-12-02, pull request #161, issue #145): yellow, with the live covered picture and the strip "Garim Camera에 화면을 보내지 못하고 있어요. 회의 앱에는 나가지 않아요", shown when the transport's session is not feeding and its last start failed (`Status::transport_start`), whatever the reader count; a transport start in flight reads "준비 중"; the tray shows the mask with dot for the row; the bare-face rule is unchanged.
- **The drivers' "not running" pictures are owed** (issue #163, track A4): until they exist every driver shows the plain neutral frame in their place (Linux by ADR-0022; Windows' filter by the same decision; macOS still has the spike's drawing).
- **The real camera loop: the window shows the default camera's covered preview** (2026-12-02, pull request #157, P2.3 T3; ADR-0023 decision 5). `garim-app::source`: a file check first (the runtime library's path absolute, both files present; what only loading shows is issue #133), the default device, one consumer at 1280x720 and 30 fps, the pipeline with the preview on and the capture clock, provisional limits (167 ms capture timeout, 333 ms output limit). A reader count that is not known does not keep the loop (provisional until phase 3). `main` uses it in place of the placeholder; development builds take `--onnxruntime` and `--model` for the window too. From this merge on the plain binary opens a real camera while its window is shown: workers and reviewers run tests, `--self-check` and the examples only. Nobody has looked at a real camera through it yet: the first look is a hands-on session with the maintainer. Known: first run on macOS with the camera permission undecided fails the start and nothing retries until the window is shown again (A4-7); hidden to the tray on macOS the loop stops although a meeting application reads, until the reader count is known (B1a); on Linux and Windows the default device is the first listed (issue #148).
- **The fake transport can keep failing its start** (pull request #167, issue #162): test support for the window's standing "cannot be fed" row.
- **CI**: the formatting job's toolchain install failed three times on the runner on 2026-12-02 and passed on rerun (issue #165).
- **Decisions of 2026-12-02, the last round.** The two controls under the preview approved (their look, the six emoji's Korean names, the English strings, their behaviour: ui-spec sections 4 and 8). ADR-0021: a reader whose running graph is stuck may hold the view; the notice's third case; three slots confirmed by measurement; a reader lapped by a live host is not told "not running"; the filter trusts `Frames` only with an explicit label of medium or higher. ADR-0022's decision list carries the accepted residue, `privacy-invariants.md` names it, and ADR-0017 has one output conversion rule (#164).
- **For the hands-on sessions, added 2026-12-02 (last).** The first look at a real camera through the window (the camera permission prompt is the maintainer's; first run on macOS needs the window shown again after allowing). The controls in the dark appearance and with VoiceOver, Narrator and Orca; a held arrow key against the live cover. Windows: does Zoom, Teams, a browser or OBS ever sit in a running graph without pulling frames (minimised, camera off): the stuck-reader case of ADR-0021.
- **The two controls under the preview; A4-5 is complete** (2026-12-02, pull request #166, step S4). 가리는 방식 (four equal segments) and the second control in a slot of one height (six swatches for 마스크 색 / 가림 색, three sizes for 모자이크 크기, six emoji drawn bare with a corner badge); the 배경 row's place kept empty; each control is one Tab stop and a radio group; a choice reaches the loop in the same pass and is written to the settings file once it has stood for 500 ms, on hide and at exit; the settings the controls do not own pass through a save unchanged. A4-5's steps: S1 #101, S2a #113 and #131, S2b #110, S3 #105 and #118, S4 #166. Hands-on rows for it: the dark appearance, the screen readers, a held arrow key against the live cover, Windows and Linux.
- **The "연결 안 됨" row is pinned over delivered frames** (2026-12-02, pull request #170, test only, on #167's `set_start_fails`): the row stays over three delivered frames while every transport start fails, each frame's covered picture is shown, the start is tried again on each, nothing is handed to the driver, and the row goes when the failure clears. Closes the gap #161 named.
- **The reader watch, part 1 (phase 3's first task)** (2026-12-02, pull requests #171 and #172). ADR-0012 amended: one `ReaderWatch` per host process in `garim-vcam`, the one source of the reader count for the host's decisions; macOS first (the extension's count read and listened to with no feed and no stream, Garim Camera looked up again on device-list changes and every 5 s; `Unknown` while absent, not alive, before the first look or once two looks were missed: never older than 10 s of awake time); none on Linux and Windows until their host-start tasks. Nothing reads it yet. Next: the keeper's input (with lane A4's recovery plan), then App Nap, then starting a host that is not running (B1's spike). Hands-on rows: no permission prompt from the bundled application; the watch survives the extension being replaced; a reader starting changes the count within a second; Core Media I/O delivers on the watch's queue. CI: issue #173 (macOS runner jobs cancelled unassigned after 15 minutes).
- **Found by lane A4's survey for failed starts (2026-12-02), each with its owner.** First run on macOS does not recover by itself after the camera permission is allowed (the request's completion handler is to reach the keeper as "try again now": coordinator and A4). A capture error never ends or restarts a running loop, and nothing reopens a device (a cross-lane hard call in A4's recovery plan). The app bundle had no `NSCameraUsageDescription` then (the host bundle carries it since #328, 2026-12-03). Windows: another program holding the camera is not mapped to "busy", and Media Foundation clients may share a camera without any failure (lane B2 measures first). Issue #133: whether a loop whose detector cannot be built keeps the camera (the same plan).
- **B3-1, the Linux virtual camera's writer** (2026-12-02, pull request #169). `LoopbackCamera`, Linux's `SystemCamera` (ADR-0023): finds Garim's v4l2loopback device by its label, takes it as writer (1280x720 YUYV, BT.601 limited, `keep_format` 0, the timeout image the neutral frame, 32 priming writes), writes one whole frame per `write` converted from BGRA with ADR-0017's one rounding rule, reports "not feeding" on a held device and "driver absent" without one. Ten device rows pass in the Linux guest on v4l2loopback 0.15.3; the uncleared-buffer residue is as ADR-0022 item 7 states. With it every system has its host-side transport on main. Not in it: creating the device (B3-2), the helper (B3-3), CI on a real module (B3-4), the usage monitor (B3-5), mapped output buffers. `BUDGETS.md` row owed: `output/bgra_to_yuyv_1280x720` 633 / 640 / 647 µs on the Apple M1 under load, budget not set.
- **The Linux capture backend never lists or opens Garim's own camera** (2026-12-02, pull request #177; issue #148 closed). A node whose sysfs name is `Garim Camera` is refused before it is opened (the listing skips it; opening by id is "not found"), with a backstop on driver plus card after `QUERYCAP`; other loopback devices stay listed; the label and driver name are checked against the writer's source by a test; checked in the guest under strace. Accepted and stated in the module: an unreadable name means one open judged by the backstop; containers that renumber devices; a foreign device with the same label. Windows: measured not to apply (Media Foundation's listing does not show the DirectShow filter). `Capture::default_device` is thereby safe on every system.
- **B2-3a, the Windows filter reads the host's frames section** (2026-12-02, pull request #176). The DirectShow filter no longer draws a test picture: on each tick it reads `Frames` (ADR-0021): opened by name read-only, trusted only when its owner is the user (compared by value) and it carries an explicit label of medium or higher, its header checked by the same verdict as the Rust side (the fuzz seeds replayed in C++), the newest slot read under the two sequence checks with barriers, a frame shown only while younger than 333 ms by its stamp, converted from BGRA to I420, YUY2 or NV12 by ADR-0017's rule. With no fresh frame it sends the neutral frame (both placeholder kinds until #163); a reader lapped by a live host is not told "not running". The view is kept while the graph runs and closed from the control thread on pause and stop, and when a stream ends (ADR-0021 gained the accepted sentence on a stream ended by the consumer's own failure). Measured in the guest: conversion 1.2-1.5 ms a frame native, 4-7 ms emulated, no lapped tick; three slots confirmed. CI registers the filter and reads it through a DirectShow graph per reader kind (x64 and x86 on Intel; ARM64, x64 and x86 on ARM) against the Rust test host and with none, asserting content only. Not yet: the reader's record and `Wake` (after the reader watch), starting the host, the product CLSID and registration check (#158), `QueryAccept` (#175), cadence and real consumers (hands-on).
- **Decisions of 2026-12-02 for the reader watch.** ADR-0012's amendment accepted (#171). The privacy checklist names device nodes (#174). Windows IPC for the watch accepted: `host_beat` in `ReadersHeader`, layout version 2 (`Local\GarimCamera.2.*`), the filter keeps its record while the beat moves. Issue #178 (a Windows host below medium integrity must leave at start-up).
- **Windows "camera busy", measured** (2026-12-02, lane B2, the guest with a real webcam, ten runs, error codes and timings only): two Media Foundation clients do not share the camera; when another program holds it Garim's open succeeds at every call and the first frame callback, 3 to 58 ms later, carries 0xC00D3704 (`MF_E_HW_MFT_FAILED_START_STREAMING`), the same whether the holder is another Garim, Edge or Firefox; when Garim holds it first the others are refused and Garim's stream shows one gap of 70 to 250 ms. So on Windows "busy" is the first frame's error, never the open's; the window's row is keyed on a standing capture error, not on the kind (lane A4's recovery plan); the mapping to `Busy` is planned after the lane's reader-watch work.
- **CI**: jobs for the hosted macOS arm64 runners are at times cancelled after 15 minutes with no runner (GitHub's capacity, by its own annotation; issue #173): rerun at most once every 30 minutes.
- **The app reads the reader watch** (2026-12-02, pull request #179). `RealSource::new` makes the process's `ReaderWatch` once and keeps it until exit; a running loop's reader count is, in order: unknown until its virtual camera is made; zero while the transport's session is "driver absent"; unknown while the transport feeds nothing ("not feeding", "not started"); else the watch's count where the system has a watch (macOS), the transport's elsewhere. The keeper is untouched. On macOS a stalled watch (10 s) now stops a hidden-window loop under the provisional rule, until the keeper reads the watch. Hands-on rows: the real app attaches the system's watch; the watch and a feeding transport's listener in one process both see the count.
- **Windows capture: a camera another program streams reads `Busy`** (2026-12-02, pull request #182). The backend maps `MF_E_HW_MFT_FAILED_START_STREAMING` at the first frame to `CaptureErrorKind::Busy` (the W3C `NotReadableError` bucket, which also covers a hardware start failure; Chromium confirms with the sensor activity monitor only to choose its message text) and remembers why a stream was lost, so `Busy` is reported until the camera is closed instead of once. `Busy`'s doc in `garim-core` says so. Nothing in the window changes yet; on Windows `Busy` comes from the stream, never from `open`. Left: the example's diagnostics print no buffer code or matrix on Windows; hands-on rows (a second program on a real desktop; the privacy switch off).
- **A keeper test's race is fixed** (pull request #185, issue #184): `a_frame_sent_during_a_stuck_stop_is_still_seen` waits for the view before asserting; proven with an injected delay; no product change.
- **The roadmap was truncated for about an hour** (2026-12-02): #180 replaced the file with its six new entries (a script opened it for writing before reading; merged without reading the diff's size); #183 restored it. Docs pull requests are merged only after their added and removed line counts are read.
- **`BUDGETS.md`** has the row for the YUYV conversion (#181).
- **Windows capture tests no longer depend on the machine's cameras** (2026-12-02, pull request #186): the listing test asserted an empty device list (false wherever a camera is attached, and its failure printed the camera's name and USB path); it now asserts that the real listing succeeds and that COM and Media Foundation start and stop in pairs, printing nothing of a device. Gap recorded: no test covers how a listed source becomes a `Device` on Windows (needs a seam over the enumeration).
- **For the macOS host-start spike (lane B1's first task, ADR-0012 rule 2)**, surveyed 2026-12-02: nothing in the repository posts or observes a notification or registers an agent yet; whether a post from the sandboxed extension reaches a per-user launch agent is untested anywhere; the verdict needs the maintainer (signing, installing and approving the extension, registering an agent, a stock Mac, a second logged-in user). Preparable without them: the plan, the "post only on the change from zero" rule with tests, the agent's plist template, the app's started-by-a-reader mode and 30 s quit on fakes.
- **Windows capture diagnostics report the last buffer's code and matrix** (2026-12-02, pull request #188): `camera_diagnostics` said none for both after reading frames; it now reports the code (NV12 or YUY2) and the stated matrix of the type the reader's samples are read by, once a sample has arrived (on the guest's webcam: NV12, BT.601); one atomic store per sample. Owed by lane B3: the Linux backend records "the last buffer" only after a frame was published, where the doc says "arrived" (the doc stands).
- **Decisions of 2026-12-02, the last round (Windows).** The five-second idle wait is withdrawn (one second on `Wake` in every state; a 250 ms beat while any record is claimed). The two liveness rules are independent (`Readers` and `Wake` follow the beat, `Frames` its own freshness). The filter counts its heartbeat at least every 250 ms whatever the frame interval, and a consumer blocked downstream beyond the host's timeout is freed. The product takes a new CLSID, fixed for good, one for every architecture. Each goes into ADR-0021 with the pull request that implements it.
- **The mapped-output-buffers spike, so far** (lane B3, the guest): mapped buffers queued in a cycle gave a reader only the writer's frames on v4l2loopback 0.15.3 (10 of 10), 0.15.4 and upstream main at d4af902 (3 of 3 each); the dequeue-then-queue loop works only from 0.15.4; plain `write` without priming still shows unwritten frames on upstream main, so the reported issue 678 is not fixed there. Still to measure before an ADR-0022 amendment: tearing, the page tail and third-party maps, the timeout image's role, cost, 1280x720.
- **The Linux backend records the last buffer's code at arrival** (pull request #190), as the doc says and the other backends do.
- **The macOS host-start spike is prepared** (2026-12-02; ADR-0012 rule 2, lane B1's first task). Branch `spike/b1-host-start` (never merged): the extension posts the Darwin notification `me.netwalk.garim.reader-arrived` when its reader count leaves zero, and a tiny launchd agent checks in for it and writes one line; plan, design and implementation each through a red team, and the privacy review (no blocker). The verdict needs the session at the Mac (install and approval, registering the agent, a rollback): the procedure is written. Found on the way, for the decision between the shapes: the post makes the moment a reader arrives observable to sandboxed processes without the camera entitlement, with its timing and the fact that Garim is installed; ADR-0012 accepted posting by anyone, not observing; shape 2 (a resident agent reading the property) has no such disclosure. No project was found that starts its host this way; three camera extensions post Darwin notifications to a process that already runs.
- **F0 of A4-6** (2026-12-02, pull request #194): a settings file whose whole-frame cover is `image` made the loop report the image policy and the window say "고른 이미지를 보내고 있어요" while the renderer draws a solid frame for every fill (issue #50). `UserSettings::pipeline()` now asks the loop for the solid fill whenever the setting is the whole-frame cover, so loop, row and strip agree with what is drawn; the stored `image` is kept and returns with #50 (the test `pipeline_sends_solid_for_a_stored_image_fill_until_issue_50` flips with it). What is sent did not change. A departure from ui-spec 4's image row until #50 (self-approved by the coordinator under the delegation).
- **A detector that cannot be built fails the start before a camera is asked for** (2026-12-02, pull request #195; step C1 of the capture side of recovery; the start half of issue #133): each start builds the detector once (`source::detector_builds`, the default of `Source::from_parts`; first call in a process 24-79 ms, later 5-15 ms on the keeper's thread) after the file check and before the device list. A detector failing during a run is still open.
- **Correction to the mapped-buffers spike entry above** (lane B3, 2026-12-02): "the dequeue-then-queue loop works only from 0.15.4" was wrong. `vidioc_dqbuf` is the same in v0.15.0, v0.15.2, v0.15.3 and v0.15.4 apart from the opener lookup (all move the dequeued buffer to the list's tail); the removal of the buffer (`list_del_init`, then `EFAULT`) is only in Ubuntu's packaged source (0.15.3-1ubuntu2), as ADR-0022 said from the start ("Ubuntu's package carries a patched output dequeue"). The decision is unchanged: queue by index, no dequeue.
- **macOS capture: the camera runs in the format Garim chose, or the open fails** (2026-12-02, pull request #196; found at the Mac the same day). The device was unlocked before the session started, so the session's default preset changed the format and every buffer was refused: an external webcam delivered nothing, and the built-in camera worked only because the preset's choice happened to be Garim's. The device now stays locked for configuration until the camera closes (as OBS does; Apple's stated cost quoted in the module), both frame durations are fixed from the chosen range's own values, and an active format that cannot be cropped to the output fails the open. Measured on two cameras: the webcam 0 frames before, 300 at the chosen size after (1280x720 and 640x480); the built-in camera at 640x480 likewise. Not proven by tests: the lock held over time, interruptions, another application sharing the camera; the fixed rate keeps the camera from lowering it in low light.
- **Found at the Mac on 2026-12-02 and still open:** the order of the device list changes between runs, so "the default camera" is not stable until camera choice exists; too many detections that are not faces in a cluttered room (the detector's threshold and the tracker on real scenes); a debug build delivers about 8 frames a second (never judge the picture on one); the extension's feeder list keeps dead hosts.
- **Hands-on session at the Mac, 2026-12-02** (results in the coordinator's notes). Seen for the first time: the covered preview of a real camera (optimised build: the extension received 30 frames a second, no placeholder tick, delay median 17 ms); the reader watch working in the running app (a reader arriving changes the window's badge; with the window hidden the loop stops when the reader leaves). Found: a running process never sees Garim Camera return after the extension is switched off and on (ADR-0012's correction); a host resting in the tray does not wake for a reader (the keeper's reader demand, step K1c, after K2); the webcam format bug (#196). Not done: the host-start spike (prepared on a branch; needs signing, two installs and approvals), the sink-ownership rows, the tray's and the dark appearance's look.
- **Decided on 2026-12-02 under the maintainer's delegation to the coordinator** (each recorded as self-approved and reported): the cross-lane recovery rules (the capture side reopens inside the running loop, as OBS does; a retry only on an event or a new demand, never a timer; the detector before the camera; the permission answer as an event); Settings (A4-6): rows that cannot work yet are left out, the preview's demand ends while Settings or About is shown, links on macOS and Windows and plain text on Linux; Windows: the registration check reads keys only; Linux: v4l2loopback 0.15.0 to 0.15.2 stay admitted, untested with the mapped writer (Debian 13 ships 0.15.0). Kept for the maintainer: the confirmation and wording for 그대로 보여주기, a Debian 13 guest, the recovery rows' wording, Garim Camera's return (restart notice or self-restart), the host-start spike.
- **Windows capture: how a listed source becomes a `Device` is pinned** (2026-12-02, pull request #191): the mapping is one function (`device_of`: the symbolic link as the id, the friendly name; skipped when the link cannot be read as a string; an empty name when the name cannot), tested on attribute stores built in memory; issue #189 holds the open convention (a name that is not valid UTF-16) and what stays uncovered. Its comment now says that all three backends record the last buffer at arrival.
- **The loop's status says when a capture error stands** (2026-12-02, pull request #198; K1a of the recovery work, lane A4): `Status::capture_standing`: a capture error that is not a timeout sets its kind; a timeout, another stage's error and a frame of another size leave it; a frame at the loop's size clears it. Nothing reads it yet (the keeper's retry and the "cannot open" row will).
- **S1a of A4-6: Settings and About are screens of the window** (2026-12-02, pull request #201, lane A4). The top bar has a Settings button (before Close on Windows and Linux); Settings and About are screens of the same window with a back button and their title (bodies empty until S2 and S4). While one of them is shown the window asks for no loop, as a hidden window does (a reader keeps its loop), and a bare-face warning is drawn on them from the keeper's facts. Escape goes back one screen. Known and not fixed: a closed notice strip can stay closed for a new episode that began while Settings was shown, as across hiding today. A recorded departure on macOS: a Settings button in the bar against Apple's guidance (Cmd-, comes with S1b). For the Windows and Linux trays: `TrayEvent::Settings` and `TrayLabels::settings` arrive with S1b; their trays add a 설정 item between 가림 열기 and 가림 종료.
- **A second Linux test guest: Debian 13** (2026-12-02; the maintainer said yes). `garim-debian`: Debian 13.8, its own kernel 6.12.118, the packaged v4l2loopback 0.15.0-2 (dkms: built and loads), 2 processors, 3 GB, a 16 GB sparse disk; installed unattended from the verified official arm64 image (checksum and signature checked by lane B3) with a preseed; key-only SSH, no password anywhere. It belongs to lane B3 (`docs/lanes.md` to be updated), reached through `~/.garim-notes/debianguest/run.sh`. Its purpose: the measurement owed for v4l2loopback 0.15.0 to 0.15.2 (ADR-0022). The Mac's data volume had 13 GiB free that day: guests and builds are sized accordingly.
- **B2-2b, the Windows reader watch** (2026-12-02, pull request #193). On Windows `system_reader_watch()` gives a watch: made once per process (a second call, a process below medium integrity or an impersonating thread get none), it creates ADR-0021's `Readers` and `Wake` on the calling thread and keeps them for the life of the process; one worker waits on `Wake` (a second while no record is claimed, 250 ms while one is), beats the new `host_beat` word at every wake-up, scans on start, on `Wake` and about once a second, and survives a failed step; `readers()` is unknown while the names are held, before the first scan, after a failed step and when the last scan is over two seconds old; `held()` says that another program has held the names for two seconds. The loop's transport creates only `Frames` and reports no count. Layout version 2 (`Local\\GarimCamera.2.*`). Not yet: nothing claims a record (the filter's side, B2-3b, next), so the count on Windows reads zero with a filter streaming.
- **C3: camera access is asked before any device is listed** (2026-12-02, pull request #200). `Capture` gains `access_status()` (never asks) and `request_access(on_answer)` with `Access { Granted, Pending, Refused }`; on macOS one request serves every waiter and `open` no longer asks; the app's source asks after the detector check and before listing, keeps the last answer (`access_state()`) and calls a hook once per answer (`on_access_answered`; nothing attached until the keeper's retry). Windows and Linux unchanged. Not proven by a test: the real prompt and its answer (a first run with the permission reset, the maintainer's). Owed: a sentence in ADR-0008/0013 for the two trait members.
- **The owed measurement on v4l2loopback 0.15.0 passed** (2026-12-02, lane B3, in the Debian 13 guest, kernel 6.12.118, the packaged 0.15.0, #197's branch at b6fe66a): 2 of 2 raw-call rows, 14 of 14 camera rows, the every-byte hand-over row 100 of 100; one take 1.5 to 4.1 ms at 2 buffers. 0.15.1 and 0.15.2 remain not measured (their handlers and timer functions are textually identical to 0.15.0's).
- **B3-2, the Linux writer queues mapped buffers** (2026-12-02, pull request #197, lane B3). The take maps every output buffer, fills all, queues all but the last, starts the stream and queues the last; frames are then written by index and queued; no dequeue. With it the stated Linux exception narrows (item 7 of ADR-0022's decisions and `privacy-invariants.md`, reworded the same day): a reader that streams is no longer handed memory Garim did not write once the take has cleared `keep_format`; three residues remain and are named there.
- **The Linux take logs the module's version** (2026-12-02, pull request #204, lane B3): read from `/sys/module/v4l2loopback/version`, shown escaped, on the "device is taken" line (at info when it changes) and on a refused take's line; nothing behaves differently by version; not read while the device is held or already feeding. Not observed: the line on a real take (the example installs no log subscriber).
- **K1b: a retry re-arms a failed start and reaches a camera standing on an error** (2026-12-02, pull request #206, lane A4). The keeper gains `Keeper::retry(RetryCause)`, `RetryHandle`, `LoopSource::attach` and `Started::reopen`. A retry only counts and wakes the keeper; a failed start is re-armed by the demand returning or by a cause that fits its error (the user: every failure; a permission answer: a permission error and "not found"; an arrived camera: "not found"; a loop that ended by itself: the user only); a wanted running loop standing on a capture error gets a fitting retry as one `reopen(cause)` call (the user: any kind; permission: a permission error; a camera: "not found" only). No bound in the keeper: a contract on `attach`. The real source's `reopen` is `None` until C4a/C4b.
- **S1b: the tray's 설정 item and Cmd-, on macOS** (2026-12-02, pull request #205, lane A4). The macOS tray menu has 설정 between 가림 열기 and 가림 종료 (`TrayEvent::Settings`, `TrayLabels::settings` in the shared part of `platform`, for the Windows and Linux trays); 가림 열기 always lands on the main screen; 설정 chosen while hidden starts no loop. Hands-on rows owed on a Mac: the item opens Settings; Cmd-, opens Settings (a real key press is covered by no test); with the window hidden, 설정 does not light the camera.
- **F1a: the whole-frame cover draws a fitted picture** (2026-12-02, pull request #207; issue #50's first half). `garim-render` gains `CoverPicture`, `FittedPicture::fit` (cropped about the centre to fill; area-averaged when reduced, bilinear when enlarged) and `CoverArtwork::whole_frame`; `FaceNotFound(WholeFrameCover(Image))` copies the fitted picture into every row, with no picture the solid fill. Nothing hands a picture in yet (F1b, after lane A4's S2).
- **K2a1: three rows for a start that failed** (2026-12-02, pull request #209, lane A4): 카메라 확인 (the camera is busy or not found; also while a running loop's camera is gone), 카메라 확인 (no usable picture format), 가리기 안 됨 (face detection could not start; the camera was not opened); none can be closed, none has a button yet (다시 시도 comes with K2a2). `docs/ui-spec.md` section 4 gains the rows and 4.2 loses its "camera busy or unplugged" line (the row replaces it; 카메라 선택 returns as its second action with camera choice). The second sentence is the coordinator's wording, self-approved under the delegation of 2026-12-02.
- **C3b: the answer to the camera-access question retries the start** (2026-12-02, pull request #208). `Source` implements `LoopSource::attach`: its access hook calls `retry(RetryCause::Permission)`, so on a first run allowing the camera starts the picture with no other action. Known and left: an empty camera list just after the grant fails with "not found" and nothing retries until C5. Not proven by a test: the real prompt (hands-on).
- **C4a: a camera can be asked to reopen** (2026-12-02, pull request #212). `garim-capture` gains `ReopenCause`, `Reopen` and the trait member `reopener(&camera)` (default none); the fake backend records requests; the app's source puts the handle into `Started::reopen`. No backend reopens yet (macOS next, C4b; then the Windows and Linux lanes), so nothing behaves differently. ADR-0013 gains the amendment naming the trait's three new members. Binding on each real backend: tests that a call after the camera dropped opens nothing and that the first frame after a reopen has a new generation.
- **A flaky window test fixed** (2026-12-02, pull request #213, issue #211, lane A4): `hidden_survives_a_failed_start` hid the window before the keeper had looked, so no start came; two tests now settle the start before hiding. Reproduced with a delay before the keeper's look, not retried into green.
- **Hands-on rows owed on a Mac for K2a1 (#209):** with another app holding the camera, open Garim: the badge reads 카메라 확인 with its sentence and no picture; unplug an external camera while Garim shows it: the row appears over the neutral picture.
- **The Linux spike runner refuses Garim Camera's own node, not every run with the module loaded** (2026-12-02, pull request #214, asked by lane B3). `guard_not_garim_camera` refuses when `/sys/class/video4linux/video<n>/name` is `Garim Camera` or cannot be read, before the runner's own `v4l2-ctl` opens in `case`, `watch` and `system-rate`; the module-wide guard, its two overrides and the regular-file testing variable are gone. The red team found the first plan wrong: the guard was not redundant with the backend's refusal, because the runner opens the node itself. Owed by lane B3: one listing and one `case` run in a guest with the module loaded.
- **#214's runner checked in the Ubuntu guest** (2026-12-02, lane B3; module 0.15.3 loaded, a device labelled Garim Camera present): `list` exit 0 with one device (the guest's `vivid` test driver) and no Garim line; `case` on vivid's node exit 0, 300 frames, interval median 33.2 ms; `case` on Garim's node exit 3 ("is Garim Camera; the runner does not open it"). Limits: vivid, not hardware; `watch` and `system-rate` not run; Garim's device had no writer. Guest change: `~/.apport-ignore.xml` was overwritten (two older entries gone; the runner prints the line to add when one is missing).
- **S2 of A4-6: the Settings list, with the confirmation for 그대로 보여주기** (2026-12-02, pull request #215, lane A4). Settings lists 영상에서 얼굴을 못 찾을 때 (흐리기 / 가리기 / 그대로 보여주기), 가리는 범위 and the 가림 정보 row. 그대로 보여주기 is selectable in the window for the first time, behind the confirmation: choosing it only asks; only the dialog's own button stores it; leaving it asks nothing. The dialog: 가린 채로 두기 first and focused (Enter, Escape and a click outside keep the cover); arrows do nothing in it; a double or triple click does not confirm; the confirm button is disabled for 500 ms; the dialog closes, keeping the cover, when the window loses focus. Implementation red team: seven rounds, all on accidental presses of the confirm button, each closed with a test that failed first. To watch on Linux guests: a click on an inactive window that opens the dialog may see it close at once (fails safe).
- **B2-3b, the filter is a counted reader** (2026-12-02, pull request #218, lane B2). The DirectShow filter claims a record in the host's readers table while its graph runs (a nonzero token by compare-and-swap from the first record; no random-number call inside the consumer, no address in the token), counts its heartbeat from the streaming thread at least every 250 ms (plus the time one delivery takes) whatever the frame rate, by cutting its frame wait into slices, and sets `Wake` after every claim and reopen; it judges the host by `host_beat`: after more than a second without a change it closes `Readers` and `Wake` without clearing its record, looks again at most every 250 ms and holds again only when the beat differs. Pause and Stop clear the record and close everything. So on Windows the reader watch's count is now real: a host can rest with no camera open and be woken by a consumer starting to stream. Graph tests on CI: one reader per running graph, zero after Pause and Stop, a killed reader's record freed, a 1 fps graph never freed, a restarted host fed again. Not shown by a test (hands-on): a sandboxed reader; a consumer blocked downstream for more than a second in a real meeting app (the camera closes and reopens under it). Not yet: the app does not start from the filter; `QueryAccept` (#175). `THIRD_PARTY.md` gains a row for three lines of splitmix64 (public domain).
- **C4b: the macOS camera reopens inside its running hand-off** (2026-12-02, pull request #217). `AvFoundation::reopener` is implemented: the camera's own serial queue stops the session and drains its delegate, puts a timeout in every mailbox (the next frame starts a new capture generation), looks the device up, and starts again on the same session. It acts only while no frame has arrived since the last error, timeout or reopen; a device- or permission-caused request also waits out an interruption unless the device is known to be gone; the user's acts during one. The same unique id is reopened; when it is gone only the user's request falls back, to the camera a fresh start would open. Requests during a run join it. The camera's drop makes every handle do nothing, waits for a running reopen and tears down. Red team: design 2 blockers (a stale frame could start the new generation; tests could have opened the built-in camera), implementation 1 blocker (a refused picture left every reopen doing nothing) and 4 warnings, all fixed; privacy review clean. Not provable by a test (hands-on): that a real reopen delivers frames again; whether macOS posts the interruption's end; a camera's id across ports. With it `Started::reopen` is `Some` on macOS.
- **F1b: the whole-frame cover shows the bundled background picture** (2026-12-02, pull request #219; closes issue #50). With 화면 전체를 가리기 and the fill "image", a face that is not found gives `assets/backgrounds/photos/living-room.jpg` (decoded once per process, 24 ms in a release build; fitted once per loop start), every pixel from the picture. A picture that does not decode means the solid fill, and the settings boundary then asks for the solid fill so that what is reported is what is drawn. The strip now reads "얼굴을 못 찾아서 배경 이미지를 보내고 있어요". Reachable today only through a settings file that stores the image fill (the row comes with F2). Licence: `zune-jpeg` direct in `garim-app` (ADR-0007); the photograph's CC0 is stated on Commons and not yet reviewed there: its source, its date (2017-05-03, before Unsplash left CC0) and the fallback to `lake.jpg` are recorded in `photos/SOURCES.md`. Stated gap: no test shows the "picture exists" fact reaching the first start (a hands-on row).
- **S4 of A4-6: About** (2026-12-02, pull request #222, lane A4). About shows 가림을 만든 이야기 (ui-spec 7.1's note), 만든이 (a fluent message; the English line a draft pending the maintainer's answer), 홈페이지, 이메일 and 버전. The two addresses are plain text, not links and not selectable; nothing on any screen can ask to open an address (a test clicks every address on every screen); no dependency was added. Opening addresses is issue #220. A4-6 now has on main: navigation, the tray's 설정 and Cmd-,, the list with both radio settings and the confirmation, About; left: S3 (언어), F2 (가릴 화면), and the rows that wait for their features.
- **K2a2: 다시 시도 on the rows of a failed start** (2026-12-02, pull request #223, lane A4): on the camera row's start half, the cover-not-started row, 멈춤 after a failed start, and the bare-face warning over a failed start; `Keeper::retry(User)`; a held key counts once; nothing under a dialog; the button sits at the strip's trailing end. The format row has none (a retry fails the same way), and the running loop's camera row gets it with K2a3. Hands-on rows owed on a Mac: with another app holding the camera, open Garim: 카메라 확인 with 다시 시도; press it while the other app still holds: 준비 중, then the row again; release and press: the picture; the button's look in both appearances.
- **B3-2b, Garim Camera's device is found or created** (2026-12-02, pull request #225, lane B3). `garim_vcam::ensure_device()`: a scan for the one node labelled "Garim Camera"; with none and the module loaded, the control device `/dev/v4l2loopback` is opened, locked without waiting, scanned for again and the device added with `V4L2LOOPBACK_CTL_ADD`: exclusive caps, 4 buffers, 10 openers, 8192x8192, every value given because the module fills four of them from its load options when zero (found by the plan's red team, then measured). Outcomes: `Found(n)`, `Created(n)`, `Ambiguous { count }` (two labelled devices: none taken, none created), `ModuleAbsent`, `NotPermitted`, `Contended`, `Failed { call: EnsureStep, errno }`. It opens no video node, handles no frame, removes nothing; nothing calls it yet (the helper, B3-3). ADR-0022 amended: what the device is created with; why 4 buffers; two creators; who may create. Measured: device tests 4 of 4 and camera rows 16 of 16 on Ubuntu 26.04 (0.15.3) and Debian 13 (0.15.0); the create test passes with the module loaded under hostile options; one take at 4 buffers 4.8 to 13.3 ms; the new node answers `EACCES` for 7 to 19 ms until udev has applied its group. Owed: the helper (B3-3); several users on one machine (the maintainer's question).
- **Disk** (2026-12-02): the maintainer allowed deleting what harms nothing running. Removed: the main checkout's `target` (3.2 GiB, left by a mistaken lint run and an editor) and finished work directories in the coordinator's scratchpad (about 3.3 GiB); 10 to 17 GiB free.
- **Three flaky window tests fixed** (2026-12-02, pull request #232, issue #230, lane A4): the 다시 시도 tests waited for the keeper's `Starting` phase and then asserted an exact start count; the keeper publishes the phase before it calls the source, so the count could still be the old one (it failed #227 on Windows x64 and #231 on Windows ARM). They now wait for the phase and the count together. Reproduced with a 200 ms delay before the count, not retried into green. Tests only.
- **C5: a camera that arrives wakes the keeper** (2026-12-02, pull request #226). `Capture::on_arrival(notify)` (default: nothing). macOS: one observer of `AVCaptureDeviceWasConnectedNotification` for the life of the process; an arrival counts for a device the listing would list (not Garim Camera); the app's source turns it into `retry(Device)`: a start that failed for lack of a camera is tried again, and a running loop standing on "not found" is asked to reopen (the same device only). **Decided by the maintainer on 2026-12-02:** Garim may open a camera that arrives with no click, a Continuity Camera phone included; phones stay in the listing. Not provable by a test (hands-on): that macOS delivers the notification in Garim's process, on which thread, and that present cameras are not announced.
- **The maintainer's standing words of 2026-12-02 (afternoon):** sentences (rule texts, ADR wording) are reviewed later, all at once, and work proceeds meanwhile; agents may open the real camera and look at its picture for checks; what harms nothing running may be deleted without asking (#228).
- **Windows filter: `QueryAccept` says only what the stream does** (2026-12-02, pull request #235, closes #175, lane B2). While its allocator is committed the output pin admits only a type that describes the running stream (the same format and frame interval; rectangles empty or the whole picture) and, stopped, any of its three formats as before. Before, the pin promised a format the stream never switched to. Hands-on rows: which consumers call `QueryAccept` or attach a type to a sample. Issue #229 (an older allocator race) stays open.
- **Issue #236 closed with no change of behaviour** (2026-12-02, lane A4): no closing frame is sent at a stop. The drivers already bound what a consumer gets after a stop (Windows: the neutral fill at the filter's next tick; macOS and Linux: at most 333 ms of the last frame), an ordinary stop has no reader at all, and no producer read sends a final frame. Quit is the case left for a hands-on row (the process ends without joining the keeper).
- **F3: 마지막 화면에서 멈추기, the last covered frame held still** (2026-12-02, pull request #239; asked by the maintainer). A fourth choice for a person whose face is not found: Garim sends again the last frame its cover drew covered, for at most 60 seconds by capture time, then the solid whole-frame cover. `garim-core`: `FaceLostSetting::Freeze`, `FREEZE_BOUND`; a cover reports "the solid cover instead" through its input (`CoverInput::drew_solid_instead`), honoured by `compose` only for a freeze plan. `garim-render`: with `RenderSettings::keep_covered` the cover keeps one frame, only after a successful draw of a `Covered` plan in which every region came from a detection in that frame, with its capture generation and time. `garim-app`: the stored name `freeze`, the option between 화면 전체 가리기 and 그대로 보여주기 (it does not ask first), a notice row and strip. ADR-0004 amended (the picture cover and the held frame); `privacy-invariants.md` and `CLAUDE.md` invariant 1 changed, on the maintainer's word to proceed with the wording still to be reviewed. **The stated limit:** a face, or part of one, that the held frame did not cover stays visible for up to 60 s. Cost: about 0.06 ms a covered frame at 720p while the setting is on. Known: the Settings list is now taller than the default window (two rows below the fold).
- **B3-3 H1, the Linux camera helper** (2026-12-02, pull request #240, lane B3). **Not to be started on any user's machine, nor on the guests outside its own tests, before H2 (the transport's resting state); not installed for users before H2 and H4 (the app's start by a reader).** With H1 alone a user who opens Garim by hand while nobody reads sees "can't send the picture to Garim Camera" until a reader comes; a host left in the tray does not take the device for the next reader; every start by a reader opens the window. `garim-camera-helper` (`platform/linux/`, a thin `main`; the decisions are a state machine in `garim-vcam`'s Linux side) finds or creates Garim Camera's device, keeps one read-only descriptor on it, takes it as a writer with the placeholder and sends nothing, starts the host on a reader's arrival and lets the device go, and takes it back when the host's writer or lock has closed. The rule: it holds unless a reader is there and either a host runs (read from the host's one-instance lock by a shared, non-blocking probe) or the 10 s start allowance runs (Garim's own figure; no outside precedent). No polling: the count is the module's usage event; a node appearing, the device's node closing and the host's lock file closing are inotify events; the only periods are the allowance and 2 s after a failed take. The host is started by a plain spawn; the unit's source text sets `KillMode=process` and `RestartPreventExitStatus=2`, with no `[Install]` section. Measured on Ubuntu 26.04 (0.15.3) and Debian 13 (0.15.0): the raw-call tests 4 of 4 and the camera rows 27 of 27, eleven of them the helper's. ADR-0022 amended. Not tested: the sleep taken when the wait call itself keeps failing; nothing ran as an installed systemd unit. Owed: H2, H3 with H4, H5.
- **B3-3 H2, a host rests while the helper holds** (2026-12-02, pull request #243, lane B3). The camera helper now holds a second lock (`garim-camera-holding.lock`) from just before its take until after its stop. A host whose take finds Garim Camera held, after an open of the node, looks at that lock: locked means Garim's own helper holds the device, and the host rests (its start answers without taking, the session reads `Owner` with no reader, nothing is opened or written); every later pass looks again and takes the device by the ordinary take once the helper has let go, with the neutral frame first. The lock directory and the three lock names are defined once, in `garim-vcam` (`helper::locks()`), which names `dirs` on Linux for it (ADR-0007; the fuzz workspace's lock gains the same packages). The shared fake has a resting switch. Both guests pass the device suites (Ubuntu module 0.15.3, Debian 13 module 0.15.0: 4 + 30 rows). Stated in ADR-0022 and still open: a host with a hidden window takes nothing when a reader comes (K1c with the Linux reader watch, H3, parked); the locks can resolve to different directories for a unit and a menu-started host (the move under `$XDG_RUNTIME_DIR`, before H5); the helper is not installed or started for anyone. Hands-on rows unchanged.
- **The fix for issue #234, a test that rested on timing** (2026-12-02, pull request #245, lane A4). The bare-face 다시 시도 window test rested on who wins the keeper's stop (camera closed, then the pipeline stopped; in between the loop may send one neutral frame that the fake virtual camera accepted, so the last accepted frame was not the bare one). The test now makes the fake virtual camera refuse frames before the loop stops and asserts the last published policy where the stop produces it; two more waits that the start-up neutral satisfied too early now wait for their own frame. Tests only; the pull request lists the flow's eight hand-offs.
- **Camera arrival on Linux** (2026-12-02, pull request #241, lane B3). The Linux capture backend now implements `on_arrival` (the contract of #226): a thread (`garim-arrival`) watches `/dev/v4l/by-path` with inotify, the links udev makes for each camera, and falls back to watching `/dev/v4l` and `/dev` while those directories do not exist. A link that appears is probed (`QUERYCAP` on a bare open, no stream); a camera gives one notice. A node that refuses access when its link appears (udev makes the link before the seat ACL is applied) is held by name and probed again on the node's attribute change seen through the `/dev` watch, since a watch cannot be placed on a node the user may not read. No timer polling; an overflow of the queue rescans the links. ADR-0013 has the Linux sentence. Guest check on both guests with a loopback device as the arriving camera (with and without group access; the Debian guest without a desktop session correctly gives no notice to a user who never gets access). Hands-on rows that remain for the maintainer: a real USB camera plugged in during a desktop session (timing of the link against the seat ACL), and whether a bare open lights a real camera's light.
- **Windows: the product CLSID and the registration check** (2026-12-02, pull request #227, lane B2). Garim Camera's filter now has its fixed product CLSID `{D75DA6C3-A8AB-4E26-A7D9-52FCAD776E24}`, defined once in `garim-vcam` and generated into the filter's header. Before it feeds, the host checks that the filter is registered: per registry view under `HKEY_CLASSES_ROOT`, the video-input category's Instance key for the CLSID and the CLSID's `InprocServer32` with a non-empty string default (keys only; no file is opened). Not registered in either view gives `WaitForDevice` with `DriverAbsent`, so the "Garim Camera is not installed" state is reachable on Windows; a view that cannot be read is "undecided" and does not block. `Owner` is reported only after the first frame was sent, and refused tries are paced. The test host prints `session=<state>` and exits 1 with "Garim Camera is not installed"; CI runs both in two two-minute steps on x64 and ARM. ADR-0021 carries the third amendment of 2026-12-02 (identity and registration). Hands-on rows left: none new.
- **K2a3a, the keeper's view says whether a camera can be reopened** (2026-12-02, pull request #231, lane A4). The keeper's view now carries `can_reopen` (the running loop can be asked to reopen its camera) and `reopening` (read live, with the keeper's lock released, from `Started::reopening: Option<Arc<dyn Fn() -> bool + Send + Sync>>`, which the real source gives as `None` until C4c); both are false with no loop and from the moment a loop is stopping; a getter given without a reopen is ignored; a panicking getter reads false and is logged once. A user's retry that meets a healthy loop is used up (it cannot reopen the camera at a later error); device and permission events are still kept. `LoopSource::attach`'s contract is corrected. Nothing reads the two facts yet.
- **A4-6 S3, the language setting** (2026-12-02, pull request #233, lane A4). Settings has a third group 언어: 시스템 언어 따르기 (default, first), then each shipped language by its own name ("English", "한국어", the same in every window language; the pseudo locale is never listed). The choice is stored under `language` (`system`/`en`/`ko`; unknown reads as `system`; not a pipeline setting) and decides the window's language at the NEXT start; a note under the group, "다음에 가림을 열 때 바뀌어요." (the lane's draft), shows only while the stored choice would give another language than this run's. Because the list is now taller than the window, keyboard focus is scrolled into view in the shared group code: a group that gains the focus, the item an arrow steps to, and the 가림 정보 row, by the least scroll, at once; a pointer click never scrolls. Precedents in the pull request (restart-to-apply: Signal, Firefox, OBS; endonyms: Firefox, OBS, W3C; focus into view: HTML `focus()`, Qt `ensureWidgetVisible`, GTK `scroll-to-focus`, WCAG 2.4.11). A4-6 is now complete on main except what waits on other things: 가릴 화면 (F2, the cover picture row) and About's links through the opener (K2b).
- **C4c, a camera says whether a reopen is under way** (2026-12-02, pull request #249, lane C). `Capture::reopener` returns `Reopener { ask, reopening }` in place of the `Reopen` alias. On macOS the fact is `true` from a request until its run decides it is not needed, or, once the run has acted, until a frame is handed over, an error the backend posts, or `WARM_UP` (4 s) after the restarted session began; `false` once the camera's drop has begun. Within the warm-up a further request does nothing unless the device is known to be gone. The silence check's mark no longer moves backwards (a race found by lane B3). `Publisher::fail` counts errors; the fake has `set_reopening`; `garim-app`'s source gives the keeper the fact. Stated limits: a receiver's own timeout or not-found does not end the fact (at most 4 s once the reopen acted; no bound while a request is queued or running); the 4 s rests on one day's measurement (0.13 to 0.82 s to a first frame) and on precedents that disagree (libwebrtc on Android 4000 ms; Blink 3.33 s, off by default; Chromium on Linux 1 s; Chromium on macOS no bound before the first frame), to be re-measured by hand; no test reaches `start_device` on a real device. Linux and Windows keep `None` until their lanes' halves. Next: K2a3b (the row), the Linux and Windows halves.
- **The app's side of a resting Linux transport, and tidying** (2026-12-02, pull request #251, lane A4). No behaviour change. `Output::start`'s comment says what is true since the Linux transport can rest (a resting `Ok` can follow a failed start; resting is not a failure); two pipeline tests pin it (a resting start clears a failed one, nothing is sent while resting, the first frame sent after rest is neutral and carries no frame number; also when the transport rested from its first start) and a view-model test pins that a resting transport reads as the existing resting row with the bare-face-in-the-preview rule still ahead; the keeper's module doc no longer claims a neutral frame after a stop (issue #236's outcome); the window tests' tidying owed from #233 and #245.
- **K2b1, About's homepage and e-mail open** (2026-12-02, pull request #255, lane A4). Garim has an address opener, `platform::open(Address)` (crate-private), over a closed list of two constants (`Homepage`, `Email`): macOS `NSWorkspace` `openURL:` on the UI thread (no `unsafe`); Windows one `ShellExecuteW` "open" between `CoInitializeEx` and `CoUninitialize` on a short-lived thread per call (the fifth `unsafe` exception; a thread that cannot start is logged); Linux nothing. A failure is one warning line with the KIND and a code, never the address. Its doc says it must never be called from an elevated process. About's 홈페이지 and 이메일 rows are links on macOS and Windows (whole row, address shown, external-link glyph, role link; a click, or Enter or Space on the focused row, asks once; nothing under a dialog), plain text on Linux. The window is given the opener as a value, so no test can reach the real one. Manifests as ADR-0007 names them; no new package. Issue #220 stays open for 카메라 설정 열기 (K2b2). Hands-on: nobody has made a real open yet.
- **K2a3b, 다시 시도 on the camera row of a running loop** (2026-12-02, pull request #259, lane A4). A running loop that stands on a camera error (the row 카메라 확인) offers 다시 시도 where its camera can be reopened inside the loop (`can_reopen`: macOS today; Windows and Linux keep no button on the running row); a press asks the keeper for a retry with the user's cause. While a reopen is unanswered (`reopening`) the camera row reads 준비 중 with no button, neutral, tray hollow mask; the row and its button return when the fact turns false with the error standing; the picture when frames return. The rule sits inside the running camera row's rule: bare-face rows, the permission panel and the Garim Camera rows stay above; a covered picture never reads 준비 중. Sources for the hard call are in the pull request (Signal's network row and Telegram's connecting widget replace a retry link by a connecting state; Firefox keeps the text and disables the button). Three accepted oddities are written at the rule (no bound while the system starts a device; a press racing returning frames; a camera arriving that needs no reopen). This closes the recovery row for a running loop on macOS; nobody has seen it in a real window.
- **Camera reopen on Linux** (2026-12-02, pull request #263, lane B3). The V4L2 backend implements `Capture::reopener` on the contract of #249. On a request the capture thread, when no frame has arrived since the last error, timeout or reopen and no reopen is still warming up, tears the device down, puts a timeout into the mailboxes (the next frame starts a new capture generation) and opens again by the one open path. The recorded node is checked against what the last open recorded of the camera (`QUERYCAP`'s `bus_info` and `card`, the node's sysfs `index`) before anything is configured: a different camera there is opened only far enough to read what it is; only the user's request opens another camera, the one a fresh start would open, once. The receivers' timeout marks a stream as not delivering. The pure fact, its record and the 4 s warm-up are copies of the macOS backend's, byte for byte (39 lines), to move to one place with the Windows half. Device rows against the kernel's `vivid` driver pass 12 of 12 on both guests; both vivid rows no longer assert the test machine's speed (the older one, on main, failed 2 of 12 on the Ubuntu guest before). Stated: the warm-up is not measured on Linux (no physical camera in the guests); two cameras of one model exchanged on one port read as the same camera; a stronger request during a running pass is not served again by itself. With it the running camera row's 다시 시도 (K2a3b) appears on Linux too. Hands-on rows: a real camera's unplug and replug, its light on a reopen, the time to a first frame.
- **Linux is paused** (2026-12-02, evening; the maintainer's decision: "일단 지금 하는것까지만 마무리하고 중단하자. 맥이랑 윈도우에 집중"). The Linux lane finishes pull request #264 (the autostart entry and the helper that ends itself when the entry is gone; called by nothing yet) and stops. Nothing is removed: the Linux capture backend, the virtual camera on v4l2loopback, the camera helper, their tests and the Linux CI jobs stay on main, and a change to shared code still gets its Linux arm. Not built and not planned until the maintainer says to resume: the setting that turns the start by a reader on (M2), the reader watch (H3) with the app's start by a reader (K1c) on Linux, packaging, a PipeWire transport. Never checked on real hardware: every Linux row of the hands-on lists (a real USB camera, Plasma, sway, the camera's light, first-frame time). Before a first release the targets are macOS and Windows.
- **Windows: the filter starts the host** (2026-12-02, pull request #256, lane B2). Garim Camera's DirectShow filter now starts the host when a reader streams and no host runs (ADR-0012 item 2; ADR-0021, amendment "the filter starts the host"). A streaming run starts it at most once, only until the host has served it, and only when the readers table is absent; one start per process in ten seconds. The start is a thread-pool work item that holds the filter's module: one `CreateProcessW` with the user's own environment, no inherited handles, the default error mode and normal priority on the interactive desktop, a breakaway from the reader's job asked for and once more without it after error 5; the command line is the quoted path and `--started-by-camera`. The path is the `REG_SZ` value `HostPath` under `HKLM\SOFTWARE\Garim` (64-bit view, no expansion), accepted only for a file named `garim-app.exe` on a fixed local disk by drive letter. No start from session 0, below medium integrity, an AppContainer, another user than the session shell's, the full half of a split token (the maintainer's decision of 2026-12-02), a restricted token, or with registry virtualization on. The placeholder's neutral time became a state of the run (fresh, counting, over). **Nothing is started for users yet:** no installer writes the value, and the app does not yet accept the argument (a host started with it exits with a usage error); the installer writes the value only after the app's half exists (ADR-0019's note). Measured: the token rows on a logged-on desktop of the guest (a standard user; an administrator's filtered and full halves), and on CI's hosted runners the product's own step with a real HKLM value starting the test child on x64, x86 and arm64. Not run anywhere: a real consumer's graph starting the real host (waits for the app's half). Hands-on rows left for a real desktop with real consumers: Zoom and Teams against the filter; the positive start once the app's half exists; a consumer on a private desktop; antivirus's effect on the start.
- **C6, "no camera" is its own capture error kind** (2026-12-02, pull request #261, lane C). `CaptureErrorKind::NoCamera`: no camera is listed, decided from the backend's device list by the app's source, never from a failed open; no backend returns it; an `open` that finds its camera gone stays `NotFound`. The keeper re-arms it as `NotFound`; `reopen_cause` and the window's `camera_unavailable` name it beside `NotFound` (both unreachable today); `start_failure_of` maps it to today's row, so the window's words do not change: until K2c a start that finds no camera reads as the "cannot open the camera" row with 다시 시도. A new test makes a kind missing from the list the policy's "every error sends the neutral frame" tests walk fail. ADR-0013 says what an empty list means per system and where the precedents split. Stated, not built: Windows without Media Foundation still lists an empty list (the Windows lane's task, before K2c); whether an arriving camera restarts a `NoCamera` start differs per system (macOS yes; Windows no: no arrival notice there); a running loop whose camera was unplugged with none left stays `NotFound`. By hand: an iPhone as the only camera (per the SDK header it is in the macOS listing on 14 and later); a Mac with no camera; on Windows the listing with the camera privacy switch off.
- **B3-3 H5, the camera helper is started by an autostart entry the user turns on** (2026-12-02, pull request #264, lane B3; the last Linux change before the pause). On Linux the start by a reader is a setting, off until the user turns it on, and the setting is one file, `<configuration home>/autostart/garim-camera-helper.desktop` (`privacy-invariants.md` item 2). `garim_vcam::helper::Autostart` writes it on the user's act (atomically, quoted by the Desktop Entry rules) and starts the helper, removes it, and reads its state (absent, Garim's text, changed outside Garim); nothing writes or repairs it at any other time; a development build writes and starts nothing. The entry carries the configuration home it was written under: the helper compares it with its own, as directories, and exits when they differ, so a helper runs only under the configuration home of the Garim the user turned it on in, which closes the limit of #246. The helper watches the `autostart` directory and ends, device released, when its entry is gone, and looks again before every start of a host; it starts no host without a display variable or after five failed starts in 500 s, and a start it declines leaves the device held. The systemd unit file was removed. Measured on GNOME with a probe entry; device rows pass on both guests (4 + 34). **Nothing calls `Autostart` yet**: the window's switch (M2) and the helper's installation beside the host are not built, so no entry is written and no helper is started for anyone. Not measured: Plasma, sway, systemd's generator's reading of the `Exec` line (fails closed). The lane's state at the pause, what was never run on real hardware and the order to resume in are in its hand-over note; both Linux guests are powered off, not deleted.
- **#262's first step: on Windows a message says so when the window cannot be opened** (2026-12-02, pull request #268, lane A4). When the window was never opened because the drawing surface could not be made, Garim shows one system message box (title the program's name; "가림 창을 열 수 없어요. 이 컴퓨터의 그래픽 드라이버를 업데이트하면 해결될 수 있어요." and its English, drafts), only where the process's window station is visible, then exits with code 1 as before; the log line first. `window::run` returns `Failed { error, opened }`. Both guest rows were made on the product binary in the Windows lane's guest: over SSH no box and an exit by itself in 0.3 s; in the desktop session the box with the text, the log line before it, a second start exiting as "already running", OK closing it. Found beside it, for the Windows product (with the tray work): the product binary is a console-subsystem program (a console appears beside the box or the window from a double click). The larger fix for #262 (another way of drawing) waits for the maintainer.
- **K2b2b, while the system is asking for camera access the window says so** (2026-12-02, pull request #269, lane A4). The keeper's view carries what the source said about camera access when its last start returned (`LoopSource::access`; read on the keeper's thread after each start, with no lock held, and written in the same critical section as the start's outcome; `LoopView::access`; the real source forwards `access_state()`). With a permission error and the access still pending the window shows a row of its own: badge 준비 중, no picture, the sentence "카메라 사용을 허용하면 바로 시작해요" (accepted by the maintainer on 2026-12-02; its English a draft), no action; the refused panel only after a refusal; the tray shows it as a starting camera. Windows and Linux unchanged. Accepted and stated: one keeper turn of the refused panel when the answer lands in the instant a start returns; an answer given while hidden starts nothing until the window is wanted; a prompt that is lost is only re-read (C3c, open in lane C).
- **Capture reopen, Windows half (C4, #270).** The Media Foundation backend now reopens its camera through `Capture::reopener`: one owner thread stops and drains the old session (the flush come and no callback running, inside a bound; after a refused flush it waits for running callbacks inside the same bound and leaks only if that does not come), releases the device, advances a session number and fails the receivers with a timeout under the hand-off's lock, lists the cameras, chooses (the configured one; for a user's request, a fallback when it is gone; `NotFound` when nothing is listed) and builds a new session; requests made while a pass runs join it and the strongest cause decides, read after the listing. A sample from an old session is never published (the session number is compared in `publish` and in `lose`). The drop keeps its one-second bound; the close shares the drain (ADR-0016's amendment says what a user could notice); the warm-up clock of 4 s starts at the first sample request (ADR-0013). Tested with scripted sessions only: 210 unit tests in the Windows guest twice in a row, CI on both Windows runners. Not measured, needs a real camera on Windows: a reopen that delivers again, the link across ports, the first-frame time against the 4 s bound, recovery from "busy", wake from sleep, and the three rows of ADR-0016's amendment.
- **The Windows listing without Media Foundation (#273).** `MediaFoundation::devices` returns `NO_MEDIA_FOUNDATION` (`capture(Other)`, fatal) and calls nothing when the Media Foundation libraries are absent, as `formats` and `open` already did; it no longer returns an empty list, which the app read as `NoCamera` (the C6 entry above said "stated, not built": built now). For K2c: such a start fails with `Capture(Other)`, the row is the general "stopped", nothing re-arms on device or permission events, and only the user or a new window demand tries again. The start is the listing's only caller; a reopen job cannot exist without the gate; the Windows backend registers no arrival watcher. Stated: the changed test was not seen failing against the old code (the guest was held by another build); CI ran it after the change on both Windows runners. Not testable here: a real system without Media Foundation. Noted for the capture tests: `crates/garim-capture/tests/delay_load.rs` and `crates/garim-app/tests/delay_load.rs` assert `devices().is_ok()` with no message, so on such a machine they fail before their helpful text.
- **The `tests/source.rs` flake under load (#278).** Tests only. Two causes: six keeper-driven tests needed a whole start of the frame loop inside one 5 s guard, and in a test build fitting the bundled background to the frame is most of a start (6 to 18 ms in a release build: not a product defect); and waits bounded by a count of status changes, which the inference side's 167 ms capture timeout used up whatever the load, making "20 changes" a hidden three seconds (confirmed by a run: 3.2 s elapsed, one output pass, 17 timeouts). The tests' source is built without the whole-frame background; waits for a start wait on the state through the keeper; waits on the output are bounded in output passes, with a look count that only catches a hung loop. A against B under 80 CPU hogs (5 rounds) and at 20 copies (1 round): main fails every run, the change none. Not proven: the round counts were cut because the load starved the other sessions; every run used `cargo test` binaries, not nextest; the last race (the pass count read before the driver returned) is closed by reasoning, not by a run. Not seen in CI. A lesson recorded: a load test on the shared Mac is announced to the other sessions first.
- **K1c-2a (#275): the app accepts the argument a camera reader starts the host with** (`garim_vcam::STARTED_BY_CAMERA_ARGUMENT`, alone, in every build). Such a start takes the one-instance lock, logs one line about itself and ends, with no window and nothing written for the user: exit 0 whether the lock was free or held by another Garim, exit 1 when the lock could not be tried; a failed start environment returns first as before. A host that runs without a window comes with the idle quit (K1c-2b, after K1c-1); until then the filter's host path stays unwritten. Not run: the real binary with the argument; a start by the real filter on Windows.
- **The neutral frame while a resting host wakes (B2, #279; ADR-0021's amendment "a resting host's beat is proof of a start", #272 and #281).** A reader that starts streaming while the host rests in the tray found `Readers` and no `Frames` and said "Garim is not running" until the host had opened its camera. The filter now takes the host's beat seen to change in a table it holds as proof of a start: a run counts its start-up allowance from a proof once, from its first look at the table (never from the proof, so the allowance is not extended) and only while the host has not served it; a let-go ends a count from a proof and drops one not yet used; and between the first look and the proof a tick that would say "not running" delivers no sample, for one stretch of at most the freshness limit, never for a served run and never under a "stopping" header. A table whose beat never changes gives no proof; a flapping or faked beat gets one allowance in a run. C++ only, no layout, name, handle or host change. Tested over a fake clock and table: 50 new unit tests, 11 of 11 ctest targets on x64, x86 and ARM64 in the guest and on both CI runners; four faults each failed their tests. NOT run: a resting host that really beats against the built filter, and a real consumer against the real host, which needs the app's half.
- **K2c (#284): a start that finds no camera listed has its own row on every system:** badge "카메라 없음", "연결된 카메라가 없어요. 카메라를 연결한 뒤 다시 시도를 눌러 주세요", and 다시 시도; a camera that is busy or was not found keeps the cannot-open row; the tray shows the badge with the dot glyph while a loop is wanted. Both strings are drafts: an interim that departs from the sentence accepted earlier ("…연결하면 바로 시작해요", no button), because no arrival is reported on Windows, an iPhone's arrival is unproven on macOS and Linux reports arrivals only in part; where an arrival is reported the start still happens by itself. `window_row`'s rules are renumbered 6 to 17. Not run: the app on a machine with no camera (hands-on: macOS, Windows); not measured: whether Windows' listing is empty with its camera switch off.
- **C4d, a reopen request made as a run ends is not lost (macOS; #282).** The macOS backend kept a request in two atomics and ended a run with two stores; a request made around them was lost (a user's "try again" during an interruption that had declined a device's request did nothing) or left its rank behind (a later device's or permission's request then ran with the user's rank, which skips the interruption rule and allows the fall-back to the default camera). Now one atomic holds the request; every request queues one block on the camera's serial queue; a block reads the cause once, makes one pass and clears with a store after a pass that acted and a compare-exchange after one that did nothing, as the Linux and Windows backends do. Stated limit, the same in all three backends and pinned by a test: a request of equal or weaker rank made after a declined pass read the cause is dropped with it. Neither window was ever observed. Tests: 4 red on the unfixed code at the first commit, 223 of 223 at the merge. The first pull request of the macOS lane in its own session.
- docs (#283): the Windows README and the Windows reopen's module doc follow #275 and #282.
- **C4e, a user's request that joins a reopen keeps its fall-back (macOS; #286).** A reopen pass asked the lookup with the cause it had read when it began, so a user's "try again" that joined a pass begun for a device's or a permission's cause (the camera moved to another port, the arrival's reopen running) got no fall-back to the camera a start would open: the receivers got "not found", the press was cleared with the pass, and the keeper does not ask again by itself. Now, when the lookup finds nothing, the pass reads the merged cause after that lookup answered and, if a user's request joined and the camera's drop has not begun, asks once more as the user's; Windows' `rebuild` already did the same. ADR-0013's rule covers it as written (a joined press is the user's); no ADR text changed. Still open: a fall-back to another camera is not visible to the caller (for the picker's design). Stated limit: a press made after the pass decided on the second lookup is absorbed by the pass, as on Windows. Not testable without a device: the second lookup FINDING a camera. Tests: 9 new (5 red before the change), 232 of 232 at the merge.
- **`garim_vcam::may_feed()` (#290; ADR-0021 "Who may feed", #287).** Whether this process may be a host at all, for the app to ask before it takes anything shared: on Windows true exactly when the process's token could be read and is at medium integrity or higher and the calling thread is not impersonating (the reader watch's rule; the decision is a pure function, `watch_plan::admit_read`, with a table test of every case on every system); anything unreadable is false; elsewhere true. The transport's own check at build is unchanged. Windows tests: true at the test's own level; false while impersonating at low and at medium; false under an anonymous-level token, where both reads fail with 1347 and 1346 (produced in the guest and on both CI runners). In CI the unreadable-token test first FAILED on both Windows runners because it asserted while still impersonating; it was changed to read under the token and assert after reverting, not rerun; what exactly panicked under the token on the runners was not found. Three commits by two sessions, since `lib.rs` is outside the Windows lane's paths. Nothing calls it yet.
- **K1c-1, part 1 of 3 (#295): the keeper's rules for a reader's demand** (ADR-0012's amendment, "It arrives in steps"): a known reader count may start the loop while the window is not shown, starts made while it is not shown are spaced, a loop that feeds nothing for a reader is released, the tray's Quit is refused only while a loop exists or is starting; the keeper takes its time from one place (`Timing`). No source answers the count yet, so nothing changes for a user on any system: for a source that has never answered, the keeper behaves as before, in particular a loop that died unseen is tried again when the window returns ("A source that does not answer the count"). Found by this part's red team and fixed: the branch had changed `not_shown()` for every source.
- **On macOS a start opens the system's preferred camera when Garim lists it (#292; the maintainer's decision of 2026-12-02 built for macOS; the trait's doc first, #291).** The macOS backend's default camera was the first of a discovery session's listing, whose order the SDK header documents between device types only in iOS wording and not within a type. It is now the system's preferred camera (`AVCaptureDevice.systemPreferredCamera`, macOS 13 and later, guarded by an availability check) when the backend's own listing contains it, else the first listed; one listing serves the membership check and the fall-back, so Garim Camera and kinds the listing leaves out are never returned. The fall-back of a user's "try again" follows, since it is the same call. Read once per start and not observed: a running camera is not switched (a stated departure from the header's request to observe the property). What a user can notice: a camera chosen in another app, an external camera with the lid closed, or an iPhone on a stand may open. **Not seen to run:** an unbundled command-line process read the property as nil with cameras listed, so until the host is in its bundle (B1d) every run opens the first listed as before; a debug event names the branch taken (no id). With no preferred camera the override answers exactly as the trait's default did (pinned by a test). Tests: the pure rule with the system's read injected, 8 new, 240 of 240 at the merge. This entry replaces, for macOS, the earlier line that `Capture::default_device` is the first camera listed.
- **T3b-1 (#288): Windows has a tray icon while Garim's window process runs:** the state glyph (white on a dark taskbar, black on a light one, following `SystemUsesLightTheme`), the state sentence as tooltip (cut to 127 UTF-16 units), a left click opens the window, a right click the menu shared with macOS. Closing the window STILL QUITS on Windows: tray-icon cannot say whether Windows took the icon, so the handle answers presence `Unknown` (a temporary departure from ui-spec 4.3 until T3b-2). On every system a tray show that did not take is sent again (at most every 250 ms), so a stale glyph or sentence does not stay after Explorer restarts. Ran on Windows: the tray's code in a windowless example in the Windows lane's guest (icon, glyph on both taskbars and at three scales, tooltip, clicks, menu, Explorer restarted twice, Quit, high contrast). NOT run: in `garim-app` with a window (a click opening the window; closing the window quitting with the icon going); the 250 ms re-send on Windows. Limits found: nothing of the tray updates while its menu is open (Windows); the glyph follows the registry value, not the taskbar's real colour; a fresh profile puts the icon in the overflow flyout, and the shell can say that it holds the icon, not that the user can see it; the menu's line is not cut (a guard to add: no real sentence is long today).
- **B1d, step 1: a host bundle is assembled and checked beside the tool bundle (macOS; #298).** ADR-0019's layout exists as an unsigned `Garim.app`: the cargo-built host as the main executable, the ONNX Runtime library in `Contents/Frameworks`, the YuNet model in `Contents/Resources/models/yunet`, the licence files under `Contents/Resources/licenses/` at their repository-relative paths, the camera extension embedded, a plist with no usage description. A CMake target outside the default build assembles it by a script that only copies; `check-bundle.sh` is ADR-0019's Confirmation for a built bundle (both files at their places and nowhere else, by content and by name; architectures; minimums; dependencies and run paths that cannot leave the system or the bundle; plist values; licence files present and not empty), with 80 test cases on synthetic bundles. What is built by `build.sh`, signed and installed today is unchanged, and `sign.sh` refuses the host bundle. Found and reported, not fixed: the shipped runtime needs macOS 14.0, the bundle says 13.0, a cargo build targets 11.0 (issue #294); the check reports that one comparison until it is decided. Owed before a release: the generated third-party licences in the bundle, the runtime's row in `THIRD_PARTY.md`, the source offer, the release check itself.
- **B1c surveyed, nothing built (macOS lane, 2026-12-03; note `b1c-state-2026-12-03.md` with the coordinator's notes).** The README's ADR number is already right (#111). The consumer-format behaviour cannot be a unit test (the getter and `setStreamProperties` are in the extension target, which XCTest cannot host); it stays a hands-on row. The spike's counters property, feeding modes and test picture stay: the owed hands-on procedures use them, and they go when the Rust host replaces the container app (B1d step 4). A correction to an earlier entry: ADR-0011 does not name the test picture; it is today's placeholder and ADR-0012's two pictures replace it. Noted for B1d step 4: the extension decodes a block code from the pixels of every fed frame for two counters, on real covered frames now: per-frame work with no use but the counters, to go with them. Noted for the paused sink-ownership task: ADR-0011's confirmation test `a_second_feeder_is_refused_while_the_owner_streams` exists nowhere, and the ignored row `the_host_reports_when_it_is_not_the_owner` passes only by the newest-client rule.
- **A stop from inside `Receive` cannot undo the next run (#229, #300).** The Windows filter's stop set its stop event and decommitted the allocator after releasing the filter's lock; a stop made by the streaming thread from inside the consumer's `Receive` could land both on a run another thread started in between, ending its thread at once or leaving every tick skipped until the consumer stopped and ran again (nothing wrong could be shown; the picture froze on the last frame). Both calls now happen holding the lock, as the DirectShow base classes' stop does; the join stays outside; the clock and the start time have a lock of their own, so the streaming thread holds none of the filter's lock while it holds a sample. Tested by order, not by a race: a probe allocator asks from inside `Decommit` whether the filter's lock is free (a test-only accessor); it failed on the unfixed code and again with only the decommit moved back out. Not tested, stated in the code: the stop event's place under the lock; that no lock of the filter is taken while a sample is held. Guest: ctest 11 of 11 on three architectures; an alternated x86 control (main and fix, three rounds each) passed 6 of 6, so the timing failures seen in busy runs are the guest's load, not this change.
- **(#297) A host that may not feed leaves before the instance check (ADR-0021, "Who may feed"):** on Windows a process whose integrity level is below medium or cannot be read (`garim_vcam::may_feed`) no longer tries the one-instance lock: a window start writes one line (`start-limited-rights`, a draft) and exits 1; a start by a camera reader only logs and exits 1; no message box. Before, such a window start held the lock for its life and every proper start ended against it. An unreadable level leaves too, as the filter does (precedents: Looking Glass, Firefox's crash handler, Chromium). Tests: `a_host_started_below_medium_exits_before_the_instance_check` and `the_lock_is_not_tried_below_medium`. Not run: a real process below medium on Windows (a hands-on row for the Windows lane).
- **Measured in the Windows guest, 2026-12-03:** Edge 158 and Chrome 158 (native ARM64) are counted as readers of Garim Camera: the filter is loaded only by the browser's video-capture utility process, at medium integrity with no AppContainer; the host's count reads 1 while a page streams and 0 within about a second of the tab closing. The capture service outlives the tab and keeps the DLL loaded. Unmeasured: Teams, Zoom, Firefox, an x64-emulated browser.
- **Measured in the Windows guest, 2026-12-03 (#297's hands-on row):** a `garim-app` process at low integrity exits with code 1 in about 0.1 s with the line `start-limited-rights` on standard error and creates neither the `garim` folder nor `garim.lock`; with `--started-by-camera` it exits 1 with a log line only; a normal start takes the lock. Seen beside it: the lock file remains on disk after a normal exit (the lock itself is released); an untitled second window of the process shows for about 180 ms beside #268's message box.
- **#304 (2026-12-03):** the host bundle's scripts pass shellcheck 0.10.0 with no finding (issue #301): `check-bundle.sh` compares versions by reading the fields into an array, and the test file's clean-up keeps the run's own exit status and cannot fail a run when a directory is already gone.
- **#311 (2026-12-03):** the loop's log says why the output went neutral. `pipeline/` logs "output changed" (with the capture state, the output state, whether the late fallback was used, dropped pairs and the count of capture timeouts), "inference state changed", "capture changed" and, at the end, "loop stopped" with totals; the macOS backend's "camera started" event carries the active format's minimum and maximum frame rate. The timeout count is private to the loop; `Status` is unchanged. No pixel, landmark or device identity is logged.
- **#310 (2026-12-03):** `pin-project-lite` 0.2.19 in both lock files: upstream yanked 0.2.18 and the earlier 0.2.x on 2026-12-02 (a soundness fix), which failed `cargo-deny` on every run.
- **#307 (K1c-1, guard B2; 2026-12-03):** a reader's use of Garim Camera starts a loop only while the app has said its tray icon is present. The keeper's `allow_reader_starts` is off until the app sends it; the app sends `presence() == Present` after it has shown or refreshed the tray, so with no tray (or one whose presence is unknown, as on Windows today) no loop starts for a reader and a loop already kept for one is not started again. This is the tray half of what Q-D asks; it does not decide Q-D.
- **#309 (2026-12-03):** the Windows driver's README names both tests of the host's refusal below medium integrity (#297).
- **#305 (B1d, step 3, first part; 2026-12-03):** `sign.sh --host <Garim.app> <app profile> <extension profile> [--minimum report]` signs the host bundle. It is told the kind and uses the bundle's contents as the guard both ways (three arguments refuse a bundle with the runtime library or models; `--host` refuses one without). It runs `check-bundle.sh` before reading a profile or the identity, signs the ONNX Runtime library first with the hardened runtime and no entitlements, then the extension, then the app with `HostApp/HostApp.entitlements` (the tool's two keys plus the camera), verifies all three and runs the check again. Two golden transcripts with stand-in `security` and `codesign` pin the tool's and the host's command order and which entitlements file is used; no test signs with a real identity or passes a timestamp. Not done: the camera usage string (D4, the maintainer's wording), so the signed host bundle cannot ask for the camera; the first real signing is the hands-on Part 0.
- **#314 (2026-12-03):** CI checks the host bundle's scripts with shellcheck as a job of its own that fails on a finding (issue #301 closed): shellcheck's own image, pinned by version (0.10.0) and digest, on a Linux runner; `ci-ok` requires it. The macOS job's step that could not fail is gone. `build.sh`, `sign.sh` and `notarize.sh` are not checked by it.
- **#303 (2026-12-03):** in the macOS capture backend the access-status read, the start request and the arrival observer's one-time registration each bring their own autorelease pool, so objects they autorelease on a thread without a pool (the loop's threads) are released at once instead of leaking; found with `OBJC_DEBUG_MISSING_POOLS=YES`, which now reports nothing for these calls.
- **#306 (K1c-1, guard B1; 2026-12-03):** a reader's count above zero is known only once camera access is granted: until then the loop's source answers an unknown count, so a reader starts nothing and no prompt for the camera appears because another application opened Garim Camera. The source notes its grant counter at each edge into a count above zero and then reads the access status once; a later grant (by the request or by its answer) lets the standing count through. A count of zero and an unknown count are untouched.
- **#308 (2026-12-03):** ADR-0012 states the two guards before a reader may start the loop of a running host (camera access granted; the tray's icon present), what Windows answers for an unregistered filter (an unknown count; the registration is read only while this process's transport has not started) with the browser measurement, and ADR-0013 gains that a camera the user chose is never replaced by another on a reopen.
- **#312 (2026-12-03): the reader watch does not count readers of an unregistered filter (the second entry condition of ADR-0012's "Where").** Measured first (the Windows guest): Edge 158 and Chrome 158 load Garim's filter in their video capture service, which runs at medium integrity outside any AppContainer and is counted (count 1 while a page streamed, 0 within a second of the tab closing); that service outlives the tab and keeps the DLL loaded. Now a scan that finds a record, while this process's transport has not started, asks whether the filter is registered (both registry views) and publishes an unknown count when it is not or when the registration cannot be read; an answer younger than a scan interval is reused, also a failed one. A started transport's count is what it was. Not run: a real browser streaming across `regsvr32 /u` against the built host; Teams, Zoom, Firefox and an x64-emulated browser not measured.
- **#318 (2026-12-03): the reader watch does not count readers while another holds the frames' name (the first entry condition).** A scan that finds a record while this process's transport is not started looks whether the frames' name exists (one open for query access, closed at once; nothing mapped or read). Only "file not found" is absence; anything else means the name is someone else's, and the scan withholds its count. `readers()` answers a withheld count as known only while a transport of these names is started now (one non-blocking try of a lock; the call never blocks); that also closes the one-scan window #312 stated. Today (demand off): a hidden loop that only a reader keeps and whose transport cannot start because another holder has the name reads unknown and stops. Stated, not closed: the microseconds between this host's create of the section and its mark; after this host's own stop the count is withheld until consumers let go of the old section. Of the three entry conditions, A and B are in; C (who may write a record) is the maintainer's.
- **#319 (K1c-1, part 3 of 3; 2026-12-03):** `open_window` gives the real source the system's reader demand, which is true for macOS only: while Garim runs with its window not shown, an application that starts reading Garim Camera starts the loop, behind the two guards (#306: no start before camera access is known to be granted; #307: none without the tray icon present), and the loop is released when the last reader stops. Its output follows the user's setting, "show as is" included (maintainer, 2026-12-03); with the window not shown the menu-bar icon is the surface, pinned by `a_bare_face_sent_for_a_reader_with_the_window_never_shown_is_said_by_the_tray`. Stated and not measured: how soon the icon says it when macOS naps a hidden app. Windows and Linux unchanged. With it `crates/garim-app/src/source.rs`, `tests/source.rs` and `tests/source/` pass to the macOS lane (`docs/lanes.md`).
- **#324 (2026-12-03):** the macOS tray handle answers whether the icon and the tooltip were set, as the trait asks and as the Windows handle does, so a failed update is tried again by the tray state. In tray-icon 0.27 neither call fails for Garim's icons, so it closes no live gap; it keeps the contract for a later library version. Asked for by the privacy review of #319. Pinned by `no_tray_result_is_dropped`.
- **#316 (the camera picker, step A; 2026-12-03):** `CaptureRequest` carries `when_gone` (`OpenDefault` | `NotFound`), fixed at `open`: under `NotFound` a reopen for the user's request that finds the camera gone opens no other camera and reports an error through the receivers; every request passes `OpenDefault` until the picker passes `NotFound`. Built by three sessions in one pull request (the type, the literals and Linux by the coordinator; `macos/` and `windows/` by their lanes), the first use of the owner's-leave rule. "The same camera" differs by system and is documented in each backend (Linux: the node with its identity; macOS: the unique id, which for a USB camera can contain its port; Windows: the symbolic link, with what Microsoft's "Instance IDs" page says and what is expected but not measured). Not run locally: the four Linux tests (CI ran them); a real camera returning.
- **#322 (K2b2a-1, issue #220's macOS part; 2026-12-03):** on macOS the camera-permission panel draws 카메라 설정 열기, which opens the Camera pane of System Settings (a constant address through the one allowed opener; no new `unsafe`), and its body gains a second sentence saying to quit Garim and open it again after turning access on (a draft; macOS itself asks for that, seen by the maintainer on 2026-12-03 in one run; whether a grant reaches a running Garim after "Later" was not tried). Windows and Linux unchanged; the Windows button with a retry at the window's return is K2b2a-2 and needs a keeper change and a measurement on a real machine. Stated limit: the panel says to quit while Garim's Quit is refused when an application reads Garim Camera; the refusal's dialog says what to do.
- **#326 (2026-12-03):** `crates/garim-vision/examples/detector_dump.rs`, a development example that runs the bundled detector as the pipeline calls it over raw BGRA frame files and prints, per frame, each detection's score and box (with `--track`, the tracker's ids and states): numbers only, no pixel or landmark, no file written, no new dependency. Made to measure the detector's false faces (the maintainer's question of 2026-12-03); the measurement's data and scripts stay outside the repository.
- **#328 (B1d, step 3, second part; 2026-12-03):** the host bundle carries the camera usage description in English and Korean. The text lives in the fluent files (`i18n/<language>/macos.ftl`, one message, marked draft); `bundle-host.sh` reads it through `usage-string.sh`, a strict line reader that refuses anything but comments, blank lines and the one message (and a text with a placeable, a control character, a bidi control or a zero-width space), writes `Contents/Resources/{en,ko}.lproj/InfoPlist.strings` and sets the plist's `NSCameraUsageDescription` to the English text. `check-bundle.sh`'s `usage` rule requires exactly that key, exactly those two languages holding only the one line the assembly writes, and the plist's text equal to the English one. Not shown: that the real permission prompt shows the Korean text on a Korean system (it needs a signed bundle and a real prompt); the prompt follows the language macOS chooses for the bundle, not Garim's own language setting.
- **#332 (2026-12-03):** the keeper's integration rig gave the keeper the real clock plus an offset, so real time counted toward its timers and four tests that advance to 9 s of a 10 s bound failed whenever their own steps took over a second (seen on #321's and #330's macOS jobs). The rig's clock is now a fixed instant plus the offset; the one test that relied on real time dates its pass on the rig's clock. No product behaviour changes.
- **#325 (2026-12-03):** on macOS each of the loop's two threads raises its own scheduling class as it starts (output: user-interactive; inference: user-initiated), through one `pthread_set_qos_class_self_np` call in `platform` (`rust.md`'s seventh exception); Windows and Linux ask nothing yet. Measured by the macOS lane on 2026-12-03: it raises the loop's rate under default-class load (about two and a half times the output state changes under 16 busy threads; the gain is the inference thread's class); for neutral drops it is untested under load by the rule set before the runs (no row counted); the blinking of 05:57 was not reproduced. Merged as described on the coordinator's decision under the delegation.
- **#321 (the camera picker, step B1; 2026-12-03):** the keeper holds a camera choice (`CameraChoice { Automatic, Chosen { id, name } }`, redacted in `Debug`), given at spawn and by `Keeper::set_camera`; a changed choice counts as a user's retry; each start is handed the choice it copied; a broken loop on an outdated choice is never reopened on it (left alone while the window is not shown, replaced when it is); the cameras are listed only when asked, with no lock held. Nothing a user sees changes: no source answers the new trait methods yet (B2, the macOS lane's) and no window draws a picker (C, with the settings key D, the UI lane's).
- **#333 (issue #294, which stays open; 2026-12-03):** Garim's own Swift code (the camera extension, the tool, the `TestPicture` library) builds for macOS 12.3, the first system with the camera-extension API: the extension's lock is `StateLock` (an `NSLock` in a class, in place of the macOS 13 `OSAllocatedUnfairLock`) and the read of a feeding client's `signingID` is guarded with `#available`. The host bundle's plist declares macOS 14.0 through its own CMake variable, apart from the compile target, because the pinned ONNX Runtime library is built for 14.0; the bundle check passes without `--minimum report`. The Rust host binary carries no deployment target. Nothing was run on a macOS below 14.
- **#334 (late hold, step 0; 2026-12-03):** the loop's status gains `timing`: `gaps` (between sent, non-neutral pairs, from the last one's capture, when longer than the output limit) and `late_ages` (the age at the take of each pair dropped as late), by three buckets, printed in the two existing log lines; a count alone logs nothing. No pair is sent, dropped or classified differently; `send_pair` reads the clock once, which the cover back-off now shares (checked by review: no test on the rig can tell). Its numbers fix the hold's bound for step 1.
- **#330 (2026-12-03):** the rule and the ADRs for the late hold: a loop that is only late may send a frame it already sent again, with a new stamp, for at most one second by the frame's capture time (`privacy-invariants.md`; ADR-0004's amendment, with ADR-0011's and ADR-0021's sentences on the host's duty amended by it). Measured on main with #325 on 2026-12-03 (one reader, nine minutes, load average up to 78): no late pair and no gap, so the one-second bound stands unmeasured. No code calls the resend until the host's change (#329) lands.
- **#335 (the camera picker, step B2; 2026-12-03):** the loop's source honours the keeper's camera choice. With a chosen camera a start opens it only when the listing made at that start holds an entry with both its id and its listed name, and opens it with `WhenGone::NotFound`, so no reopen replaces it; otherwise the start fails `NotFound` and nothing is opened. With no choice a start is as before (the system's default, `WhenGone::OpenDefault`). `cameras()` lists for the window only while camera access is granted (read, never asked), with the system's default resolved only when two or more cameras are listed. No log line holds a camera's id or name (a test over the file's text). Nothing in the window uses it yet (step C). Stated limits: the choice must carry the listed name, not the window's label; a rename or a system-language change needs choosing again; where a system reuses ids another device of the same name can stand under them; listing while a loop runs on Windows is unmeasured.
- **#337 (2026-12-03):** on Windows a visible window whose interface thread made no pass for a second lost its camera loop (measured in the guest: the tray's menu held open; a whole-process stall behind a lock; a start with the host starving the guest). The keeper now tells passes that arrive without drawing (released after a lease of them, as before, up to one pass interval later where nothing else tells the app) from no drawn pass at all (shown for up to a stall bound of 60 s after the last drawn pass; a judgement, for the maintainer to confirm); both latched until a drawn pass. macOS and Linux unchanged by construction (`platform::stall_bound` is `None`). Not fixed and not determined as ADR-0012's amendment lists them. A first cure (asking for repaints from another thread) was measured and refuted before anything was built. Confirmed in the Windows guest on the merged build (the menu held 16 s: the loop kept; 70 s: released at about 60 s; minimised: released at once); real graphics hardware and a real camera's loop are hands-on rows.
- **#338 (the CI task after #333; 2026-12-03):** the macOS job has a step that reads the built host bundle's `LSMinimumSystemVersion` and the shipped extension's `minos` and compares them exactly with 14.0 and 12.3, printing both; the bundle check runs in its default mode (`--minimum report` gone from CI; the option stays in the script); shellcheck also reads `usage-string.sh`, `sign.sh`, `build.sh` and `notarize.sh`. (The guard that was owed here, that the shellcheck list match the scripts in the tree, was replaced by #352: the job finds its scripts.)
- **#340 (the macOS lane; issue #341 open for one unexplained 62 s run; 2026-12-03):** the real-detector source test (`source_yunet`) can no longer restart its start-up window for ever. It ran the loop with the product's limits on the real clock and delivered each camera frame only after the previous was composed; starved of CPU, a late first blur frame went out neutral while a capture timeout reset the policy, until the runner's 180 s. `Source::with_limits` is a hidden seam for tests; that test and `frames_reach_the_loop_without_a_detector` run with limits that cannot interleave a timeout or a late pair, and fail with their counts if not done after 150 s. A wiring test pins that a source starts its loop with the limits it was given, a unit test that the product's source has the product's. Stated: no test now delivers frames to the real source under the product's limits (the pipeline's own tests cover the limits); a `Restart` from the real detector now fails that test.
- **#342 (the camera picker, steps C and D; 2026-12-03):** Settings has a camera group first (the default camera with the resolved one named, each listed camera, a stored camera that is not connected), shown for more than one camera or whenever a chosen camera is stored; a chosen camera that cannot be found has its own row with 카메라 선택; the "no usable format" row offers it too. The choice is kept in the settings file as the camera's id and listed name (the maintainer's decision; the one exception to the settings rule; ADR-0013's amendment), written only on the user's pick and removed by choosing the default. The stored choice carries the name as listed, never the display label. Strings are drafts.
- **#329 (the late hold, step 1; 2026-12-03):** a loop that is only late no longer sends the neutral frame. A pair up to one second old by its frame's capture is still sent under its own plan (every system); while no pair comes the output sends the last frame it sent again every 9/20 of the output limit until that frame is one second old, then the neutral frame (macOS and Windows; the Linux transport's resend is a stub, issue #327). `VirtualCamera::resend` sends only a frame whose own hand-off ended `Sent`. A hold ends at once on an error pair, a neutral plan, a changed setting, an inference panic or that thread's end, a send or resend error or panic, a start that opens a new feed, a stop; the freeze's kept frame is never held. The one-second bound is unmeasured (no late pair was seen on macOS with the threads raised); a real Windows machine under load is the row that reads `gaps`, `late_ages`, `resent`, `sent_late`. A camera that stalls is not covered: a capture timeout ends a hold.
- **#344 (step 1 of 2; 2026-12-03):** a capture silence keeps what the cover policy remembers. `CoverPolicy::capture_silence` is for a capture timeout from the same camera: it keeps the run, the face records and the neutral window, opens the start-up window again at the next frame with tracks, and makes a begun plan neutral; `reset` had dropped a remembered face region (one the tracker no longer reports, beside a detected face) and ended a neutral window early on every timeout. Nothing is shown earlier than before: a frame with no face detected or held is still neutral for one grace period after a silence, so the half second of grey after a stall on an empty scene stays (the maintainer's trade, with holding the last frame through a silence). Given up: a remembered region is no longer forgotten by a silence of any length. The plan went through three versions (the first premise was wrong; a bound of one grace period was dropped when its red team showed it decided nothing a test could pin). 17 unit tests, a silence step in the sequences suite with two wrong policies it rejects, no allocation. Not yet called by the product: the pipeline's `Stages::plan` chooses it for a timeout in the UI lane's following pull request. Not measured: a camera under about 6 fps, where every frame follows a timeout.
- **#346 (2026-12-03):** the reader watch's public doc says what Windows withholds. `ReaderWatch::readers`' doc now states, for Windows: a reader counted while this process has no started transport reads `Unknown` when the filter's registration (read at most about a second before) or the frames' name is in doubt; a scan that counts no reader answers `Known(0)`, also with Garim Camera absent; a change of the frames' name or a transport's stop reaches the count within about a second, a change of the registration within about two, and not until the stop while a transport is started; a withheld count reads as known at a start, except for a single read that meets a busy lock. The two links to `system_reader_watch` resolve on every target, so `cargo doc -D warnings` passes for `garim-vcam` without `fake`. Doc comments only. Not done: CI does not run `cargo doc`; with `--features fake` and with private items other links still fail.
- **#349 (2026-12-03):** a healthy loop on an outdated camera choice that only the window keeps is replaced after the reader count has been a known zero for five seconds; an unknown count never replaces; a pick under a reader stays as before (ADR-0013, note of that day). Not tried by hand.
- **#348 (step 2 of 2 of the capture silence; 2026-12-03):** the pipeline hands a capture timeout to the policy's `capture_silence` (kept: remembered regions, the neutral window, the time floor; the start-up window opens again), and every other capture error still resets. Pinned at the level of `Stages::plan` (a timeout that makes no policy call would send a bare frame under "show as is" a second after a silence: tested) and in the rig. From the macOS lane's reading of its backend: a present but quiet camera gives plain timeouts (the change applies); a camera gone gives `NotFound` and forgets; on a healthy 30 fps camera a plain timeout is rare, so the change matters for a slow or stalling camera, which is not measured.
- **#351 (2026-12-03):** `reader_demand`'s doc is current with #312 and #318; the macOS usage description's files are parsed and their draft mark pinned by the app's tests.
- **#352 (2026-12-03):** the shellcheck job finds its scripts: every tracked file under `platform/macos` named `*.sh` or starting with a `sh` or `bash` shebang, read NUL-separated, with a failure when none is found (the hand-written list had been left behind twice); a second step runs `usage-string.sh` on the two real `macos.ftl` files on every run. Not covered: the eighteen shell scripts outside `platform/macos`. Still owed, small: whether CI runs `cargo doc -D warnings` (links in three lanes' files first), and the `clang-format (platform/windows)` job's toolchain step, which failed twice on 2026-12-03 in rustup before anything was checked.
- **#354 (2026-12-03):** the keeper's rule for a locked screen (`set_locked`): the window never counts as shown while locked; a loop a reader keeps runs on; no start is begun while locked (built for "no" to a reader's start behind a lock, to be confirmed); the unlock waits for a drawn pass. Inert until the watchers (Windows: needs the `unsafe` exception and two `windows-sys` features; macOS: after the hands-on row). ADR-0012, amendment of that day.
- **#356 (2026-12-03):** `garim-app`'s log lines print kinds, not error texts or paths (the line for a failed load of ONNX Runtime carried the library's path, which holds the user's name in a per-user install); a scan over the crate's sources pins it. A gap that exists before and after: the loader's own reason (a wrong architecture, a missing dependency) is logged nowhere.
- **#358 (macOS capture; 2026-12-04):** on macOS 26 a capture device's class is not a subclass of AVCaptureDevice (AVCaptureDALDevice/AVCaptureHALDevice → AVCaptureDevice_Tundra → NSObject), and AVCaptureDevice_Tundra answers `isKindOfClass:` itself with a type string (`b@:#`) that objc2 0.6.5 cannot parse when it verifies a send. In every build with debug assertions the camera-arrival observer therefore panicked for every device note and passed no arrival on; a plain release build was not affected. The observer now asks the question through `objc_msgSend` with the method's prototype, without the parse. A session runtime error's code and underlying code are now logged as one warning, numbers only. Found in the picker hands-on of 2026-12-04, where the grey after a replug itself was the system's USB camera driver delivering to nobody (-11800, underlying 0x10000003), cleared by a second replug. Open: two hands-on rows on a debug-assertions build with a USB camera; a report to objc2, drafted, the maintainer's to post; reproducing the first replug's fault.
- **#359 (stop order; 2026-12-04):** the keeper asks the frame loop to stop before it closes the camera (the new `Pipeline::request_stop`, which does not join); the join stays after the close, so the camera still goes off without waiting for the loop's threads. An ordinary stop no longer logs `capture changed standing=Some(Other)` or publishes a capture error's neutral frame: what the loop reads from the closed feed is taken for the stop. Stated changes: the virtual camera's teardown now runs before or while the physical camera closes; after an ordinary stop the last picture at the virtual camera is the last frame really sent, and under "show as is" the window says the last frame sent was a bare face; a camera whose close hangs leaves the driver's own frame showing meanwhile. Precedent: GStreamer's flushing-before-stop; OBS, Chromium and linux-broadcast order the stop signal before the device goes. Not verified by hand: Apple's camera I/O layer under the wider overlap of the two closes; Windows on a guest.
- **#360 (2026-12-04):** a running loop whose camera gives no usable picture (a runtime error after the start, a failed reopen, buffers that cannot be read) shows the camera row with its own strip and 다시 시도 where the loop can reopen, where it showed only 준비 중 on grey. Shown at once; nothing reopens such a camera by itself (ui-spec, section 4). Still silent: a picture with no centred crop to the output size. The string is a draft.
- **#362 (macOS capture; 2026-12-04):** the two errors met while a camera is opened that carry an NSError (creating the device input, locking the device for configuration) are now logged as one warning each, `camera open failed`, with the step, the code and the underlying code, numbers and a fixed word only; the kinds returned are unchanged. With #358 every NSError the macOS backend maps to a kind now leaves its code in the log. Open: a hands-on row (a start with the camera held exclusively by another app, or with the permission denied, shows the line with a step and a code).
- **#364 (tests only, Windows capture; 2026-12-04):** two tests pin what macOS already pinned: a picture the hand-off refuses for having no centred crop (reached on Windows through a driver's own type change during the stream) marks the stream as not delivering, so a user's reopen acts while such pictures keep arriving (`a_refused_picture_marks_the_stream_as_not_delivering`), and after a reopen such a refusal ends the warm-up so the next request acts (`a_refused_picture_after_a_reopen_clears_reopening`). Both also assert that the session goes on after the refusal. Asked for by the UI lane for the window's "try again" on a loop standing on `capture(FormatNotOffered)`. No product code changed.
- **#365 (reader patience; 2026-12-04):** with the window not shown, a loop a reader was keeping is stopped when the count has read a known zero for the system's bound (macOS 0.5 s, Windows 2 s) or unknown for 6 s since the last turn a reader was known; Linux zero for both (ADR-0012's amendment of 2026-12-04). The bounds are in `platform` by system; the keeper's defaults are zero. While only the wait keeps a loop the row and the tray say what is being sent. The wait applies behind a lock; it never starts a camera, is not given to a loop no reader was known for, and ends at Quit. Not tried by hand: a browser reader that stops and starts its camera with the window closed keeps the same loop; the camera's close about 0.5 s / 2 s after the reader quits; the tray meanwhile.
- **#363 (docs; 2026-12-04):** the Windows lock watcher is decided as a poll of the session service once a second (ADR-0012, ADR-0010; the eighth `unsafe` exception); its build follows #365.
- **Measured in scratch, 2026-12-04 (nothing bundled, nothing decided).** Presence from a selfie-segmentation matte against a body detector, on 639 empty-room frames and an Open Images sample (274 photos with a person, 296 without), OpenCV: at the threshold that keeps the empty rooms empty the matte calls "nobody" on 66 of the 274, YOLOX-Nano on 31, NanoDet-Plus-m on 20 (about half of the detectors' misses are drawings or toys labelled as persons); no threshold misses nobody. In ONNX Runtime as the product runs it (one thread, Apple M1): YuNet 14 ms, NanoDet-Plus-m 19 ms, YOLOX-Nano 22.5 ms, the matte 2.7 ms. So 4A's person signal is to come from a body detector run every few frames and judged slowly towards "absent", not from the matte; the model needs its ADR. The masks that stand on things that are not faces: on the maintainer's clip 860 of 887 false-cover frames are remembered regions of tracks seen for one or two frames; a plan (only a confirmed track is remembered) is at its red team, and it needs the maintainer's approval of an ADR-0004 amendment before anything merges.
- **#367 (Windows lock watch; 2026-12-04):** a thread asks the session service about once a second whether the current session is locked (one `WTSQuerySessionInformationW` call; two fields read from the reply, which is freed after a successful call: the eighth `unsafe` exception) and tells the keeper on a change; the keeper's lock rule (#354) is live on Windows with it: a loop only the window keeps is released behind a lock, and no camera starts while locked. A lock is given up after three looks in a row with no answer and when the watch ends. A poll: a stated departure from every precedent read, on the guest's measurement (ADR-0012). Limits: up to a second plus a turn of latency; the UAC desktop and a running screen saver are not a lock; about 9 s after an automatic log-on read unlocked; a start behind a lock may open the camera until the first look that answers; a look that never returns while locked leaves the keeper locked. Its two Windows-only tests ran for the first time in its CI, on x64 and ARM. Not tried by hand: the guest rows (in the pull request); a typed unlock, sleep and wake and fast user switching are on the real machine's list.
- **#369 (a picture size with no crop; 2026-12-04):** a running loop standing on `FormatNotOffered` reads as one whose camera gives no usable picture: the camera row, its strip, 다시 시도 where the loop can reopen (a reopen chooses the format again, which is what fixes a changed picture size); no standing capture kind is left on the neutral row. A failed start with that kind keeps its own row. The first plan (reuse the failed start's row) was replaced after its red team showed it a dead end with a reader present. The Windows half of the button is pinned by #364. Not seen by hand (a camera that changes its size under a loop was not produced).
- **#370, #371 (docs; 2026-12-04):** the ninth and tenth `unsafe` exceptions (the macOS reopen handler; joining the starting terminal's console on Windows) and the texts of ADR-0010 and ADR-0012 for a second start that asks the first instance to show its window; their builds follow.
- **#372 (no console window on Windows; 2026-12-04):** the product binary is a GUI-subsystem program; `main` joins the console of the process that started it (one `AttachConsole` call, the tenth `unsafe` exception) after the start-up protection and before the log is set up, except for a start by the camera filter, whose parent is the reader. Stated limits: on a double click, a log-on start or a filter start the log goes nowhere, a panic's message included; "already running" and the other start-up exits that only log show nothing (not a regression: the console used to close with the process); a Garim joined to a terminal ends with that terminal's Ctrl+C or closing; the shell does not wait for the binary. Its Windows-only test (the binary's PE subsystem) and `tests/first_actions.rs` against the GUI-subsystem binary ran for the first time in its CI. Not tried by hand: the guest rows (in the pull request).
- **#376 (macOS: opening Garim again shows its window; 2026-12-04):** Garim registers a handler for the "reopen application" Apple event with the Apple Event Manager (the ninth `unsafe` exception; `objc2` alone, no new dependency), reads nothing from it, and on the next pass: a window hidden to the tray opens on the main screen as the tray's item does; a visible or minimised one is brought forward where it is; nothing once the tray's Quit has gone ahead or in a pass that also had a close request. Precedent for the route: HasteClip and Mister Download Manager (egui on winit) and lan-mouse do the same under a delegate they do not own. A test dispatches a built reopen event through the manager before and after the removal (it dies with SIGABRT if the removal is skipped). Limits: an open between Quit and exit is lost; after Cmd-Q a later reopen still sends its show commands to a closing window (expected harmless, untested); whether the window takes focus as an accessory application is not known. Not tried by hand.
- **#379 (a reopen logs what the app decided; 2026-12-04):** a pass that had "opened again" notices writes one INFO line, `opened again answer="main-screen" | "in-place" | "ignored"` (fixed text, three fixed values, no data), so a hands-on run can read from the log that the notice arrived and what was done. Limits: one line per pass that had a notice; after Cmd-Q the line would say `in-place` for a closing window (deduced, a hands-on row).
- **#380 (Windows: a second start asks the running Garim to show its window; 2026-12-04):** the running Garim makes one named auto-reset event (`Local\me.netwalk.garim.show-window`) after the lock and the window, and waits on it on a thread of its own; a window start sets it after it is known to be allowed to feed the camera and before the lock, then ends as before ("already running"); a start by the camera filter never touches it. Each signal reaches the callback of the macOS reopen (#376), so the app side is shared. A taken name is not trusted and is tried again; any other failure to make the event ends the watch. Single-instance activation is thereby built on macOS and Windows; Linux not built. Limits: the focus request is winit's (a synthetic Alt, then `SetForegroundWindow`: an application in front can show its access-key tips; without the request the window did not come to the front in 36 of 36 guest trials); an elevated window in front keeps Garim behind it with a flashing button; a second start before the first's event exists is lost; an elevated first instance may be unreachable (inferred); a held tray menu delays the window. Its Windows-only tests ran for the first time in its CI. Not tried by hand on the real binary: the guest rows.
- **#383's guest rows after the fix (2026-12-04; Windows guest, a build of 8abcf17; conhost and Windows Terminal):** a plain start still shows the log lines in the console, 6 of 6 (the case no automated test covers); `2>file` and `> file 2>&1`: the lines in the file and nothing in the console, 6 of 6 each; `2>&1 | findstr ERROR`: the ERROR line only, 6 of 6; `2>nul`: the lines in the console (the stated limit); a plain start from PowerShell: the lines, 3 of 3; over the remote shell (a pipe without the flag) the lines come down the pipe, 2 of 2. Not measured: a real machine.
- **A rolled face and the cover region, measured (2026-12-04; scratch, synthetic turns of real frames and 41 open clips).** The default region (the detector's box scaled 1.6 about its centre, axis-aligned) covers a face fully up to 30 degrees of roll; at 45 degrees it leaves at most 3 % (frontal) to 11 % (yaw 20) of the face outline bare, in 9 of 257 frames; from 60 degrees a third to a half is bare and the detector itself misses 10 to 15 % of faces and misplaces its points: a detector limit, which only the held region covers. Real clips: no webcam-tagged frame with trusted landmarks is rolled 20 degrees or more; all real rolled frames were fully covered. Planned as a small task: the region as the bounding box of the scaled box turned by the detector's eye line (+6 % region area on upright faces; at 45 degrees 1 of 257 frames more than 1 % bare). Precedents: MediaPipe turns its crop by the eye line; deface and EgoBlur stay axis-aligned with a margin (deface's default equals Garim's).
- **#383 (Windows: a redirect from cmd gets the log; a fault of #372).** Garim joins its parent's console unless its standard error is a disk file or a pipe: an attach replaces the standard handles a parent passed without `STARTF_USESTDHANDLES` (Microsoft's `GetStdHandle` page), which is how cmd passes `2>file`, so the file stayed empty and the log went to the console. The fix reads the standard error handle and its type first (the tenth `unsafe` exception as corrected in #384, approved by the maintainer on 2026-12-04). Proof: a test runs the product binary through `cmd /D /S /C` with `>nul 2>file`; at the test-only commit it failed on both Windows runners for the right reason, and passes with the fix. Limits: `2>nul` still shows the log in the console; `start /wait ... 2>file` is not helped; Windows PowerShell 5.1's own `2>file` is empty before and after (`Start-Process -RedirectStandardError` works); with standard error on a file or a pipe no console is joined, so Ctrl+C in that terminal does not reach Garim; a left-over handle value naming another object was not seen in any measured start. Not covered by an automated test: that a plain terminal start still joins the console: the guest rows are rerun on main by the Windows lane. How it was found: #372's design quoted Microsoft's flag case as the whole rule and three reviews passed it; a hands-on row caught it, and the probe row its red team insisted on made the fix safe.
- **#380's guest rows (2026-12-04; Windows guest, main 6f5f060, synthetic input, no camera):** minimised and visible-behind windows x Explorer, the Start menu, cmd and PowerShell: `opened again answer="in-place"` and the window in front 24 of 24, the second start "already running" with exit 0; a start right after the tray's Quit opened 10 of 10 and a third start showed it; a start by the camera filter never signals (6 of 6). Two starts less than about 600 ms apart lose the signal (9 of 9 at 0, 100 and 300 ms; none at 600 and 1000 ms), always one Garim. An elevated first instance WAS reached by a normal second start of the same administrator account (3 of 3; another user not tried). On Windows the tray's presence is Unknown, so closing the window quits Garim and no hidden-to-tray state exists there yet: the `main-screen` answer cannot occur today (the tray work, A4). Open: one trial in which `2>file` from cmd captured nothing while `Start-Process -RedirectStandardError` did (#372): a proper row is asked of the Windows lane.
- **Hands-on, 2026-12-04 (the maintainer at the Mac; one run each).** macOS, the window's passes (a build with a fake source): a locked screen, a window covered completely by another, and Cmd-H each gave passes with no drawn one and the keeper Idle within a second, with a new start on return; the menu-bar menu held open about 20 s did not stall the passes. The camera picker by hand: a chosen USB camera pulled and plugged in again stayed grey: the system's USB camera driver delivered to nobody (AVFoundation -11800), cleared by a second replug with Garim not running; found with it: #358, #359, #360. Native readers (Photo Booth, QuickTime Player): the count changed only at a step the user took, with no short zero; FaceTime did not take Garim Camera when it was selected (not understood). The detector on a 90 s clip of the maintainer (USB camera, 10 fps in that light): tracks at start score 0.3: 12; at 0.6: 2; the face's longest stretch with no track: 1 frame against 4 (0.4 s): the fixed criterion not met; no rule changed.
- **Researched (2026-12-03), for the maintainer:** the `clang-format (platform/windows)` job failed twice that day in the toolchain step: every job was upgrading the runner image's Rust 1.100.0 to 1.100.1 in place, and in that job alone rustup met a half-installed toolchain (2 failures and 16 self-recoveries in 29 runs; none in 288 runs of the other Linux jobs); why that job is not established. Nothing changed: a cure for a guessed cause is not a fix; it cannot recur before the next stable release.
- **Measured (macOS lane, 2026-12-03):** what #325's raise costs other work when every core is busy: a fixed 8-thread job took 12.75 s alone, 15.73 s beside the unraised loop, 17.27 s beside the raised loop (six alternating rounds; the rule set before the runs): 9.8 % for such a job. Part of it is frames the loop now infers and did not before (not split). Not measured: a job that leaves cores free, battery, heat.
- **The health-mask style, first slices (2026-12-05).** The maintainer approved #375 and ADR-0024 that day and recorded five clips of themselves for the measurements (kept in scratch; none in the repository). Merged: #375 (only a confirmed track is remembered past the grace period; ADR-0004's amendment: on the five clips no frame had a face bare under the new rule that the old one covered; the regions it drops were printed text on a box and drawn faces); #388 (ADR-0024 accepted, with its sentences in `licensing.md`, `privacy-invariants.md` and ADR-0019); #390 (slice S2: `face_pose`: MediaPipe's fit ported, then a reprojection refinement of three Gauss-Newton steps, because MediaPipe's fit turns a face away from the picture's centre wrongly, by up to 21 degrees of yaw; a face under 12 px between the eye corners gets no pose; 7.9 µs a face on an Apple M1); #391 (slice S1a: the landmark model converted by Garim from Google's Face Landmarker, 4.9 MB, with its licence, model card and conversion record; release archives leave it out until a slice loads it); #392 (slice S1b: `Landmarker`: a crop of the frame to 478 points and a presence logit; within 0.225 px of MediaPipe on thirteen synthetic drawings, on every CI platform at the first run; 0.7 ms a crop and 6.2 ms a run on an M1). Nothing of these is called by the app yet. Open as a draft: #389 (ADR-0004's proposed amendments: the standing picture and the blur of one face; the mask in profile placed from the detector's points; neither approved).
- **The health-mask style, the hold and the landmark stage (2026-12-05, later).** The maintainer approved ADR-0004's amendment for the health-mask style that day ("응 389 맞아"; #389): a found face is masked, or blurred, or the picture stands. Merged after it: #394 (slice S1c: landmarks follow a face across frames; the one-euro filter moved to `garim-core`), #395 (the hold in the cover policy: two phases joined by a token; mask states in a table beside the face records; `policy_update` measured 9 to 30 % slower with the style off under load, cause not found, accepted and recorded in `BUDGETS.md`, to be measured again on an idle machine), #397 (the hold in `garim-render`: the blur of one face, the kept frame, the standing picture, behind `RenderSettings::mask_hold`, off everywhere). Found while building and added to the amendment's costs: at a frame edge the blur follows the part of the face's box inside the picture, because the detector's box is clipped to the frame when it is decoded (#396 asks whether to keep the box beyond the frame; not decided), and nothing bounds the number of blurred regions. Still to come before anything is switched on: the wiring of the landmark stage into the pipeline (S1d, handed to the UI lane with the app slice of the hold), the mask-ready gate (S5; it must require both the presence and the five-point check: on the maintainer's recordings a frame accepted on presence alone put a mask on a cheek, and the picture stood on it for 4.9 seconds; the six pipeline tests of a standing picture are due with it), the mask's drawing and its asset's ADR (not written), and S6.
- **A mask in profile: measured three times, not proposed (2026-12-05).** The maintainer asked for it and recorded eleven scenes. Placing the mask from the detector's box and five points past about 65 degrees halves the time the picture stands, but on some true-profile frames those points sit high and ahead of the face and the lips and chin are bare; no measure built on the same points separates those frames (the best refused 19 % of good ones), and neither did three independent models measured in scratch (MediaPipe's multiclass segmentation, BlazePose's face points, OpenSeeFace's landmarks: best pair 7.2 % against a target of 5 %; OpenSeeFace places well on a tight crop but collapses under a hand over the mouth, and its training data is research-only). Past about 65 degrees the picture stands, as approved. Notes: `turned-faces-2026-12-05.md`, `profile-face-models-2026-12-05.md` with the coordinator's notes; nothing was bundled.
- **The landmark model in the host and in CI's telemetry proof (2026-12-05).** #401 (the UI lane; S1d, the first of two pull requests): the face-landmark model of ADR-0024 is found at its fixed place in each installation layout, checked against a compiled SHA-256 before any byte reaches the loader, and built through a factory whose every failure is fatal for the pose stage and logs a kind only; the self-check builds it after the detector; the release archive and the macOS bundle carry the model and its licence, and the bundle check verifies both models. Nothing in the camera loop loads the model yet. Before it, #399 gave the converted model its row in `THIRD_PARTY.md` (what Garim changed: Apache-2.0, section 4(b)) and recorded the source file's own metadata. Measured: the landmarker's build adds a few tens of milliseconds on an Apple M1 (debug self-check); on the Windows ARM64 guest, debug build, 217 to 268 ms (30 to 36 ms of it the session; the rest is the debug build's SHA-256, measured in isolation: 173 to 206 ms in debug, 13 to 14 ms in release, the read 4 to 7 ms); a release landmark step is inferred at about 50 to 60 ms. Owed by S6: when the style is switched on in a running loop, a build longer than the output limit gives one neutral frame. ADR-0007's telemetry proof now runs both models: a second measured test runs the landmark model through the product's `Landmarker` in the same process as the detector's (#403); the detector's measured run still built a bare `ort` session, not the product's (#402); the pull request after it (#404) measures a third test, the detector through the product's `YunetDetector`, and both product-path tests count their run (the count of the model's runs must be exactly one), so that a later shortcut that returned without running the model would fail the proof. #400 corrected what the docs say of the follower's caller and of the blur of one face at a frame edge; #396 asks whether to keep the detector's box beyond the frame.
- **The landmark stage wired into the loop; S1d complete (2026-12-05).** #405 (the UI lane; the second of S1d's two pull requests): under `RenderSettings::mask_hold` with the Mask style (false everywhere in the product) the inference thread observes the frame, runs the landmark model on the cover policy's targets through `LandmarkFollower` (at most two, every target every frame) and plans with the answers; with no mask-ready gate every face is answered "not ready" and drawn blurred. The landmarker is built on the first frame under the style and kept for the loop's life; a failed load is fatal for the loop. A failed build on its frame, an error of a run, and every frame while the landmarker does not exist send the neutral frame (ADR-0004's amendment as written; whether an unavailable model should blur every face instead is open with the maintainer and sits in one function). The follower is cleared on every frame that does not follow, across a gap longer than a capture timeout, after a panic and at the loop's end. No user-visible change. Next in the UI lane: the hold's app slice (two pull requests) and a gate-seam slice (`MaskGate::readiness(&self, ..)`, a scripted verdict, the six pipeline stand tests and two more). The mask-ready gate itself is S5 (#406): its plan is closed; its design waits for the maintainer's approval of a change to ADR-0004's definition of the trust check (a stand-in until the mask's outline exists: the mean distance to the detector's five points and a bound on the head's turn). Owed by S6: the text for a pose-stage failure; the build's cost when the style is switched on in a running loop (Windows ARM64 guest: debug 217 to 268 ms, release about 50 to 60 ms inferred, against the 333 ms output limit); under the other option a status fact. The mask's own ADR (0025) is not written: the working asset still rests on the topology and UVs of an openly licensed model obtained from a third-party snapshot; a rebuild on a mesh of Garim's own is being compared in scratch.
- **Measured on the maintainer's clips (2026-12-05, scratch).** A prototype of the mask style's rules: no frame with a bare face; on a clip of slow head turns the picture stood for 22.3 of 50 seconds, because landmarks are usable only to about 60 to 65 degrees of yaw (MediaPipe's own pipeline lost the same frames; the tracking crop gains about 2.8 s). Placing the mask in profile from the detector's five points cut that to 5.1 s; the maintainer chose to build it (its amendment is in #389; recordings of a hand over the mouth in profile are owed before its approval is asked). The mask's asset: a CC BY 4.0 model re-draped once and fitted in size and pleats to a recording of the maintainer wearing a real dental mask (17.4 x 12.7 cm); its ADR is not written yet.
- **The mask hold's app slice complete; the blur while the landmark model is unavailable (2026-12-05 and 06).** The UI lane's #409 and #411 (the hold's app slice, design v3): the plan's stand and the render's `stood` and `blurred` reach the window; the preview texture keeps the picture's facts; on the "Face covered" row a neutral strip that cannot be closed appears once the condition (the picture stood, or a face was blurred under the hold) has itself lasted one second, breaks shorter than one second merged, and stays until one second after it last held; two draft sentences in en and ko (`docs/ui-spec.md` section 4, #412). #413: under the hold, while the landmark model is not available every found face is covered by a blur (the maintainer's decision of 2026-12-05); the frame of a failed build or a failed run stays neutral; the landmark stage is closed on its third counted failure (ADR-0004's amendment, #410 and #412) and forgiven after 30 seconds and ten frames with landmarks, and by every frame off the style. Nothing of it can appear while `mask_hold` is false, which it is everywhere in the product. Owed to the slice that turns the switch on (S6): a status fact "masks are unavailable" (a failed load, a closed stage), a way back, and that the landmarker's factory stays fatal-only or its failures are counted. In work: the mask gate's seam (`MaskGate`, the UI lane); S5 (the mask-ready gate, #406): its measurement with the product's chain stopped at its check on 2026-12-05 (a head bent to the chest puts the landmarks on the cheek at an error the planned measure accepts) and its plan is being amended; the mask's drawing: its plan closed on 2026-12-05 after three red-team rounds (rigid placement by the pose, the pose alone handed to the output thread, an own asset with its generator, ADR-0025 to come).
- **The mask gate's seam (2026-12-06).** The UI lane's #415: the inference thread asks a `MaskGate` (`readiness(&self, track, points, size) -> Readiness`) once per face that has landmarks in a frame, after the landmark run and before the policy's plan, and gives the policy its verdict. The product passes `NotReady` (every face still blurred; `mask_hold` is false everywhere), and a panic in the gate is one of the landmark stage's counted failures (ADR-0004's amendment, #414). With a scripted gate the pipeline tests mask a face and make the picture stand: the six stand tests of the hold's app design, the allocation test with a masked face and a standing picture, and the three tests owed by the reviews of #405 and #413 are on main. Owed by S5 (#406): the real gate, the allocation test through it, and the privacy review's five requirements for a gate (no state, geometry only, no point or pose in a log, no panic, inside the landmark stage's time). S5 itself: its plan was consolidated into one text and closed on 2026-12-06 after its first measurement stopped twice (the measure is now the mean distance between the detector's five points and the landmarks' matching points over the smaller of the two eye distances, with the head's turn; ADR-0004's sentence is unchanged), and is open again for one addendum (a size floor on that eye distance: on faces smaller than about 16 pixels between the eyes the detector's whole-pixel points make the measure noise). In work beside it: the generator of the mask's own asset rewritten as one program (scratch), the design of the mask's brightness following the scene (a branch, not merged before the mask's drawing and ADR-0025), and the UI lane's plan for telling the user that masks are unavailable.
- **The window says when masks cannot be used (2026-12-06).** The UI lane's #417: under the hold, while the landmark stage is closed (the model could not be loaded, or the stage was closed after repeated failures) and a face is drawn blurred, the strip on the "Face covered" row carries a third sentence in place of "not masked yet", on the same one-second clock; the fact rides the picture, not the loop's status; any error of a landmarker build now ends the stage (ADR-0004's clause; the cost is in its list). Nothing of it can appear while `mask_hold` is false. Still owed to the slice that turns the switch on (S6): whether a user whose window is hidden, or who sees a picture with no face in view, is told (one question for the maintainer; a tray line would need a fact in `Status`); the style's switch as the way back; a second sentence if wanted.
- **The mask's geometry (2026-12-06).** #420 (slice D3 of the mask's drawing; ADR-0024's paragraph of #419 first): the pose's camera (the near plane and the tangent of half the assumed field of view) and the projection of a camera-space point to frame pixels are stated once in `garim-core`; `garim-render` gains `mask_geometry`: a rigid triangle mesh placed by a `FacePose` into caller-owned buffers, vertices snapped to 1/256 pixel, exact integer edge functions with the top-left rule, the nearest fragment, back faces hidden by an ellipsoid proxy of the head, the coverage of a pixel at four fixed sub-samples, and `opaque_at` for points, which the later rasteriser and the later mask-ready check share so that what the check calls covered is what is drawn opaque. Nothing calls it yet. Decided the same day from blind judging over 123 frames of 41 sample clips (the maintainer left these choices to measurement): the mask's white keeps a constant level (the level that follows the scene was judged worse than constant, 27 to 10 and 27 to 3, and its branch `feat/mask-light-level` is kept unmerged); no shadow is drawn on the skin beside the mask; four sub-samples at the edge. The maintainer allowed the mask's own measured constants to be published. Next for the drawing: the measurement with the asset and renderer that ship, ADR-0025, the asset, the check that nose and mouth lie under the mask, the rasteriser, the pose's hand-off. S5 (#406): the held-out run on 41 clips is in its looking stage; the size floor is 16 pixels between the eyes (decided under the same delegation; ADR-0004's rule 20 changes with S5's final numbers). Known and noted: the pose's assumed 63-degree vertical field of view is about 1.6 times too wide in focal length for the maintainer's camera (a Logitech C922: 35 pixels between the eyes at 2 metres); the metres written in ADR-0004 came from that assumption.
- **The mask gate on other people's clips; what must hold before the mask hold is switched on (2026-12-06).** The gate of S5 (#406), with the numbers fitted on the maintainer's own recordings and a size floor of 16 pixels between the eyes (17.94 to start), was run on 41 openly licensed clips of 20 seconds (in scratch; nothing of them is in the repository). Of 18,807 frontal frames 0.4 % lie under the floor; a frontal face starts a mask in 35 of 37 clips; 663 of 820 person-seconds are masked. Of 1,332 accepted frames looked at by two lookers (a set chosen near the margins): 1,230 good, 29 with a counted cost (a hand or an object at the mouth, a flap past the jaw), 4 wrong (three of a head bowed far forward, where the landmarks slide to the forehead and the pose follows them; one drawing with no face that both models take for one), 9 on a costume helmet with a moulded face (every frame of it is accepted), and 60 on which the lookers did not agree (36 of them because blur, darkness or something in front left the nose and mouth unseen). A seeded 200 of all accepted frames: none wrong at a first look. No quantity the bundled models give separates the bowed head (searched and measured; the trackers read for precedent, MediaPipe, OpenSeeFace, OpenFace and jeeliz, all rely on the landmark network's own score, which catches about half at a cost of 9 % of good frames). The maintainer, shown this and a tighter gate that refuses the four at 2.3 % of masked time and a start share of 0.89 against 0.96, kept the gate as fitted (2026-12-06). **`RenderSettings::mask_hold` stays false until all of these hold:** the mask's own ADR (0025) is accepted (met: accepted on 2026-12-07, #472); the check that nose and mouth lie under the drawn mask has merged with the rest of the drawing; the drawing's measurement has re-looked the frames above with the mask that ships, and any wrong mask of a kind not named here, or any figure above what the maintainer was told, has their answer; a set of clips of bowed and thrown-back heads has been measured and the maintainer has answered its report; and the sentences that say a found face is covered (ADR-0004, `CLAUDE.md` invariant 1, `privacy-invariants.md`, `docs/ui-spec.md` section 7.0) and a line for the user in the settings have merged on the maintainer's explicit word. Until then nothing of the hold or the mask reaches a user.
- **The `windows` crates stay on 0.62 (2026-12-06).** Dependabot's bump of `windows-core` alone (#147) cannot compile beside `windows` 0.62 and was closed; the Windows lane compared 0.62 with 0.101 item by item: nothing Garim uses differs, and `accesskit_windows` (through eframe) still requires 0.62, so moving now would put two copies of ten `windows-*` crates into the build. `windows` and `windows-core` move together, in one change, when an `accesskit_windows` release on the new line reaches Garim through eframe (wgpu does the same: gfx-rs/wgpu pull 10326). `fluent-langneg` 0.14 (#146) waits for a `fluent-bundle` release that uses `icu_locale`'s identifiers.
- **The mask-ready gate and its wiring (2026-12-06).** #423 (S5, #406): `garim_vision::mask_ready(track, landmarks, size)` answers, per face and frame, whether a mask may stay (a detection with a score of 0.6, a pose, the smaller of the detector's and the landmarks' eye distances at least 16 px, the five-point error at most 0.4845, the turn against the camera's ray at most 55 degrees) and whether it may be put on (17.94 px, 0.283, 48.44 degrees); pure, no state, no allocation, no logging. Its module doc lists what it lets through and what it refuses wrongly. The gate is stricter than ADR-0004's rule 20 (12 px) until that sentence changes on the maintainer's word. #425 (the UI lane): the app's gate is `MaskReady`, whose answer is that function; the constant `NotReady` and the app's own `Readiness` are gone. `RenderSettings::mask_hold` stays false, with a comment beside it naming the entry above ("what must hold before the mask hold is switched on"); the gate is never asked in the product. #424 (the UI lane; tests only): the pipeline tests' harness asks for preview pictures before the loop can send its start-up frame (a race seen once on CI in a test of #417; the product stores a picture before the send it belongs to; not reproducible locally, so the fix rests on the code's order, the CI log and a test that performs the old order on purpose).
- **Found the same night, measured with `garim-core`'s own policy on the held-out clips (in scratch): under the hold a wrong mask is shown for longer than it is accepted.** A frame that passes the gate for an instant can be the frame the hold keeps, and a kept frame stands: for a lone masked face up to 60 seconds, with two or more one second. On 41 clips (820 s): 646 s masked live, 146 stands with 127.5 s on screen (median 0.5 s, the longest 18.5 s and cut by the clip's end). Two kept frames were called bare by two lookers who saw the faces enlarged and covered by two who saw the whole frames (a head bowed forward, 2.1 s; a profile with the nose tip at the mask's edge, 18.5 s); 13 stands (6 s) show a mask on something that is not a person's face (a poster, a print, a drawing, a toy helmet). The frames first counted as wrong accepts are almost never shown. Keeping the last frame that met the start test instead would not help: those two frames met it. Still to measure before the list above can be met, with the mask that ships: the same under slower inference (frames are dropped newest-wins, which changes what is shown live), under the setting that holds the last covered frame still, and on the faces the app masks that the gate's measurement did not follow (the app gives landmarks to the policy's two mask targets, the measurement followed the first two confirmed tracks: about 4.7 % of masked face-frames). Whether the lone face's 60-second stand stays as decided on 2026-12-05 goes to the maintainer with those figures.
- **A lone masked face's picture stands for at most 11 seconds (2026-12-06; #429).** `garim-core`'s bound for the health-mask style's standing picture with one masked face was 60 seconds and is 11; with two or more it stays 1 second. Why: the frame a stand keeps is the last masked frame before trust lapsed, which can itself be a wrong mask, and it is then shown for the whole stand (the entry above). The maintainer left the value to measurement ("다") and allowed the rule file's sentence to follow ("응 고쳐도 됨"); ADR-0004's paragraph "Changed on 2026-12-06" has the table, the reasons and the limits: 11 seconds is the next whole second above the longest stand that ended by itself on the maintainer's ordinary recordings, it rests on one recording, and most precedents point shorter. Measured at 11 seconds: those recordings are unchanged; on 41 clips of other people the two kept frames with a bare look are shown 13.07 seconds in all, against more than 20; staged scenes of a profile held for 20 seconds and more now stand 11 seconds and are blurred after. Not changed: under the setting that holds the last covered frame still, the same kept frame can be sent for up to that setting's 60 seconds while no face is found. The value is measured again with the mask that ships and the real pipeline before the hold is switched on, and put to the maintainer again then. This supersedes "for a lone masked face up to 60 seconds" in the entry above.
- **`replay_measure`: the real pipeline on a recorded clip (2026-12-06; the UI lane's #427, #428, #430).** A development example (`crates/garim-app/examples/replay_measure/`; never packaged) replays a clip (one raw BGRA file per frame at 1280x720, by path, as `gate_dump` takes them) through the real pipeline at real time: the fake capture's newest-wins hand-off, the product's detector, landmarker, mask-ready gate and cover, the fake virtual camera, with the health-mask hold forced on in the tool's own settings only. It prints numbers to standard output and nothing else: one row per sent frame (kind: live, stood, again, kept, whole, neutral; the policy; the capture frame shown, read from a tag written into the frame's four corners; the frame whose plan the cover drew, from a mark the cover's wrapper stamps after the real cover has drawn; per region the track, the draw and the gate's verdict), with `--frames` one line per capture frame (how far it got: delivered, detected, composed, sent), totals, a `# load check:` line and a verdict (`# valid` or `# NOT VALID: <why>`; a frame that stood without a stand asked, or a held frame that shows its own capture frame, makes a run not valid). `--start-at` begins mid-scene; `--face-lost` chooses the setting. It replaces the scratch harnesses that emulated the app around the policy (a red team kept finding app behaviour they did not have: drops at both hand-offs, restarts that change who holds a mask slot, the held-frame setting). Its limits, printed in its header: late-at-the-take is not recorded; the reader copies each sent frame once under the fake camera's lock; and a run is a statement about the pipeline under the machine's load at that time (the same clip gave 69, 31, 5 and 0 of 120 frames that never reached the detector as another job's load fell), so runs are made one at a time and repeated. Next: slowed stages and injected faults by argument (the UI lane), then the measurement of what the hold shows, with the mask that ships.
- **Corrections to the entries of 2026-12-06 on the mask gate and the hold (the same night).** The product's pipeline runs at 1280x720 only: the capture crops a mode whose one side equals the output's and refuses every other (640x480 or 1920x1080 alone: `FormatNotOffered`); it never scales, although ADR-0017 says "scaled once" (noted there; issue #433). Of the 41 clips of other people used for the gate and the hold, 33 were run at 1280x720, 4 padded unscaled into it, and 4 at 640x480 or 640x360, where the detector sees faces twice as large as in a 1280x720 frame: not a configuration of the product. The profile clip whose kept frame "stood 18.5 seconds" is one of the four: that figure, and the totals it is part of (20.57 s; 13.07 s at 11 s), are withdrawn as measurements of the product; the bowed head's kept frame (2.07 s; a padded clip) stands, and `replay_measure` reproduced it and the maintainer's two long stands within 0.02 s (a pilot of 20 runs on three clips, every run valid). The gate's own figures of the held-out run (accept shares, the looked frames) include those four clips; they are measured again with the rest. From here the measurement feeds smaller clips padded, unscaled, into 1280x720 (a face at the pixel size of a person farther from a 720p camera) and says so; it never scales up (a 640x480 clip scaled by 1.5 never met the gate's start test in five runs). Also learned in the pilot: identical runs lost 0 to 220 of 600 frames before the detector under ordinary load on the development Mac, and under that loss the product sent neutral frames in mid-clip after repeats at the output limit, as its rules say: runs are made one at a time and repeated, and slowed stages are measured on purpose with the tool's next slice.
- **`replay_measure`: slowed stages and injected faults; three pipeline tests; a count of capture timeouts (2026-12-06; the UI lane's #432, #436, #435, #437).** #432: the detector, the landmark runs and the cover can be slowed on purpose (`--detect-delay`, `--landmark-delay`, `--cover-delay` in milliseconds, each with a `--*-jitter` and one `--seed`); a delay is slept in the example's wrapper before the real call; the jitter is an extra 0..=j keyed by stage, frame and run, so a frame's jitter does not depend on which frames ran; the header prints the delays asked and the totals what was really slept; the totals also count held or stood rows whose shown frame's own row was not sent (allowed by ADR-0004's rule 18; counted, not judged). No test sleeps: the pause is a function the tests replace. #436: faults on chosen clip frames (`--detect-error-at`, `--detect-panic-at`, `--landmark-error-at`, `--landmark-panic-at`, `--cover-error-at`): a detector or landmark fault is returned or panics in place of the real call with the product's own error value; the cover fault is the real cover's own refusal of an output of another size, so the real cover marks itself as when a draw fails (a failure in the middle of a draw is not imitated); an injected fault does not make a run not valid. #435 (tests only): where the threads are, a cover draw that returns an error after copying the camera picture into the output sends the neutral frame with no camera pixel, keeps the cover, is not held or sent again, and is not shown in the preview; each test was shown able to fail by a temporary mutation (two in `garim-core` by the coordinator's leave); only a `Retry` error is pinned: what a draw's `Restart` should do to the cover is open for the drawing's design. #437: the pipeline's `Status` gains `capture_timeouts` (the timeouts the inference thread has handed over since the loop started); the private counter that fed only the log is gone. This supersedes the sentence in the entry for #311 above, "The timeout count is private to the loop; `Status` is unchanged". Still to come in the tool: the mask slot and the crop's source per region, the exact timeout counts, the evidence beside a stand's end; and, when a mask is really drawn, an explicit export of the sent frames into a directory the user names (the first code that would write a frame to disk: its design goes to the privacy reviewer first). Nine causes of a neutral frame read alike from outside (`neutral`, no fallback); naming them needs a reason on the sealed frame in `garim-core`, taken up when the measurement shows it is needed.
- **The order of the mask's remaining work (2026-12-06, night).** A plan to measure what a viewer is shown under the hold by re-creating the pictures outside the product did not close in eight red-team rounds, and its successor closed only after the re-creation was dropped: a picture is looked at only when it is the one the product sent. So the look at other people's clips with the drawn mask comes AFTER the drawing exists in the product, not before: ADR-0025 (after the asset's own measurement against labelled points), the asset, the nose-and-mouth test in the gate, the rasteriser, the pose's hand-off; then the replay runs with the sent frames exported and looked at; then the report the maintainer answers; then the switch. Until that look, `replay_measure` gives numbers only (how long kept frames stand, what is sent under slowed processing and after faults); those runs are being made. The switch-on list above keeps its conditions; its "has re-looked the frames above with the mask that ships" is read as: every earlier looked frame that is SENT in some run is looked at again, the others are listed as never sent; that reading is put to the maintainer with the report and is theirs to accept.
- **What is sent under the mask hold, measured on the real pipeline: numbers only (2026-12-06, evening; in scratch).** `replay_measure` on the maintainer's 16 recordings and 41 clips of other people (33 at 1280x720; 8 smaller ones padded unscaled into it, reported apart), the hold forced on in the tool, the bound for a lone masked face at 11 seconds: 163 runs without faults asked (every clip twice under strong blur; the clips with a stretch where no face is found twice under the held-frame setting; a few with the cover slowed), and 60 with a fault injected. No run was dropped; other sessions' builds ran during many of them and each run carries its own evidence of load. **No fault of the tool or of the product:** no frame stood without a stand asked, no held frame showed its own capture frame, every total added up, and no stood or kept frame was one that had never been sent. Four runs were not valid: one clip in which the landmark model never finds a face, so the gate is never asked and every face is blurred throughout. **How long a kept frame stands:** on the maintainer's ordinary recordings the longest stands are 9.99 and 9.58 seconds and none reaches 11; their staged profile scenes stand at the 11-second bound and are blurred after; on the 33 clips of other people 258 stands with a median of 0.56 seconds, nine in ten under 1.6, the longest 3.53, none at 11 seconds and 33 at the one-second bound with others; on the 8 padded clips the longest is 5.73 seconds. These replace the stand figures of the earlier entries (the "18.5 seconds" of a clip run at a size the product refuses does not occur at the product's size). Under the held-frame setting one kept frame was shown 14.9 seconds in all (a stand of 2.5, then held while no face was found). **Neutral frames in mid-clip, with no delay asked:** 192 rows in 12 runs: 176 on two clips of crowds, sealed as the policy's own neutral, in stretches of about half a second after frames with 23 to 27 regions (it reads as the crowd window of the tracker, issue #112: an inference); a few on one recording after a gap of 198 ms between camera frames (longer than the 167 ms capture timeout: an inference); a few in runs under load. The tool cannot name a bare neutral frame's cause (nine causes read alike); the UI lane adds the cause and a count per cause to the pipeline's status, in `garim-app` (a reason on the sealed frame in `garim-core` was planned and withdrawn: the output thread knows the cause before it sends). **After a fault** (a detector error, a landmark error, a cover error; inside a stand and on a live masked frame; both settings): the first frame sent is the neutral frame in all 60 runs, 4 to 42 ms after the faulty frame's delivery, and no stood frame shows a frame from before the fault. Two things seen that follow the rules and are noted for the drawing's design: after a cover error inside a stand the policy's stand request goes on and the cover draws live instead, and under the held-frame setting a later stretch with no face found showed the frame kept before the error (allowed by ADR-0004's rule 17; it belongs to the open point of what a draw's `Restart` does to the cover); and after a landmark error on a face that is ready to start, the mask is back on the next frame. None of this says whether a mask FITS: that is looked at on frames the product sent, after the mask is drawn (the entry above on the order of work).
- **`replay_measure`: the mask slot, the crop's source, the stand lines (2026-12-06; the UI lane's #439, #440, #441).** The plans column prints a masked region's slot (`mask1` / `mask2`) and, for a track the gate was asked about, whether the landmark run's crop came from the track's box in that frame (`:detection`) or from the face's landmarks of the last frame it was followed (`:tracked`), found exactly with no product change; `# capture timeouts:` prints the pipeline's own count and how many came after the feed's end; one `# stand:` line per stand gives its sends and duration, the kept frame, the faces counted as the policy picks its bound, the stand request's not-before on its first and last row, the last live frame sent before it and the row that followed; no header line begins with a totals line's prefix. Asked of the maintainer and waiting: whether the tool may, when its user names a directory outside any git work tree, write the frames it observed sent to disk (two rules allow an explicit debug export; one sentence of `privacy-invariants.md` says never; it would be the first code in the repository to write a picture).

- **Why a neutral frame was sent: in the status and in `replay_measure` (2026-12-06; the UI lane's #443, #444).** #443: the pipeline's `Status` carries the cause of the last neutral frame, when it was sent, and a count per cause (ten causes: the policy's own neutral, a capture error, a detector or cover error, a panic, the output limit, start-up and the others the pipeline tells apart); the cause is decided in `garim-app` where the frame is sent, not on the sealed frame in `garim-core`. #444: `replay_measure` prints a `cause` column on neutral rows, a `# neutral causes:` summary and time lines.
- **The mask's asset against labelled points; the stop that stands (2026-12-06 and 2026-12-07; in scratch).** The generated mesh was drawn by the real geometry (`pose_mask`, `opaque_at`) on 57 clips and scored against points labelled blind on the faces (three label passes where two disagreed; 36 points nobody could place alike went to a look instead). By labels no point is bare on any accepted frame (held-out 0 of 143; only faces of 80 to 150 px between the eyes carry a label certificate). By the looks one case stands and stops the drawing's plan: a face turned 43 to 50 degrees, inside the gate's turn bounds, where the nose's apex in profile passes the mask's front edge (two frames called bare by two lookers, others unsettled; one clip, one track). The real pipeline, replayed eight times on that stretch, showed a good kept frame instead when nothing was slowed; with the detector slowed by 20 ms one such frame was drawn live, and with 60 ms an unsettled one stood for 3 seconds (one run each). The nose-and-mouth test planned for the gate does not catch it (the landmark of the nose tip lies inside the mask there). Options measured and put to the maintainer on 2026-12-07: accept as a stated limit; lower the turn bounds to 45.47 / 38.91 degrees (222 of 1,230 good frames of turned faces lose the mask); extend the mask's nose (not costable without a recording of the real mask in profile); a test point 1 cm ahead of the nose tip (fitted to that one track; about 2 px at that size). Neither the bound nor the point has been tested on data it was not fitted to; a recording of a slow turn without the mask is asked for first. Until the answer the asset (D2) and the gate's test (D3b) wait.
- **Jitter of the drawn mask (the same measurement).** On still stretches of recordings at about 10 frames a second the mask's nose-bridge anchor moves 0.032 of the eye distance (95th percentile) against 0.021 for the artwork cover's centre; the mask's outline moves less than the artwork's edge (0.021 against 0.047). The cheap pose filters gain little; those that reach the artwork's figure lag hundreds of milliseconds or leave the mask behind a moving head (651 and 689 refusals by the emulated nose-and-mouth test against 31; new bare frames). On two stretches at 30 frames a second the raw anchor is 0.008 and 0.003. No pose filter is proposed; clips went to the maintainer, whose eye decides. Precedents read at the source (`effect_renderer.cc` of MediaPipe, MindAR, Jeeliz FaceFilter, OpenSeeFace, Lens Studio's documentation): none hides an effect past a turn bound or tests a reference point, most rely on a depth-only occluder, Jeeliz hides on a detection score with hysteresis; MediaPipe smooths landmarks (One Euro, one face only), MindAR landmarks and the matrix, OpenSeeFace not at all.
- **Found on the way: the landmark follower restarts often on turned faces.** At 45 degrees and more the landmark model's presence falls under 0.5 on about every other frame; the follower then forgets the face and starts again from the detection (65 of 67 restarts examined; 67 of 139 accepted face-frames on the padded clips). It is why the same stretch reads differently under a small delay. No change is planned yet; a slice of its own if turned faces are taken up.
- **The mask's rasteriser and shading (2026-12-07; #452, a draft that waits for the asset).** `garim-render` gains `prepare_mask` (every refusal, nothing written) and `draw_prepared` (shading at a constant level with a fixed light, a committed tone table, blending on stored bytes, cords); the raster's coverage equals the point query the gate uses at every pixel, by a shared code path and zero-tolerance tests on the path that draws. Tests draw a synthetic mesh; nothing of the mask's own mesh is in it. Under load on an M1 a near face takes about 4 ms, two about 8.5 ms, a face filling the picture about 19 ms; budgets are not set (the frame's split is the maintainer's; the 2018-class laptop is unmeasured), and the rows are measured again idle and with the real mesh. Its design went through five blockers, the first implementation through a stop on speed; CI passes on the three systems with goldens that allow no tolerance.
- **Dependabot, 2026-12-07.** tray-icon 0.28 merged (#450; on macOS assistive apps can now open the tray menu). `windows-sys` 0.101 not taken (#447, #445): with 0.61 gone, about ten third-party crates fall back to 0.59 and `windows-link` appears twice. egui and eframe 0.38 not taken yet (#448, #451): 0.38 changes how text is laid out and drawn, which the tests cannot see; taken up at its first patch release. `windows` 0.101 again closed (#449, #446).
- **The development Mac's disk (2026-12-07).** The data volume filled during a measurement (no command could start for a while) and stays near full; sessions check free space before a build or a decode and remove stale build output. Told to the maintainer.
- **A camera with no mode at the output's size is no longer refused (2026-12-07; issue #433; ADR-0017's amendment, #454, #455, #457, #458; #459; the macOS lane's #460).** Until now a camera was usable only through a mode with one side equal to 1280x720's and the other at least as long; 640x480 alone or 1920x1080 alone meant "this picture format cannot be used". ADR-0017's amendment decides: such a mode is scaled to the output, cropped to fill, by the system where the system does it right. Measured by the two lanes: on macOS the capture output, asked for the output's size with the scaling mode "resize, aspect fill", delivers 1280x720 from every mode tried, enlarging included (two cameras, macOS 26.6.2; without the scaling-mode key the request is silently ignored); on Windows the Source Reader's video processor fits a picture into the asked size with bars, so it is asked for the mode's own proportions at a covering size and Garim's crop does the rest (synthetic files in the guest; a camera untested). Which mode is taken is one shared rule (#459, `plan_format` in `garim-capture`): a mode that needs no scaling first, exactly as before; else the frame rate first (a mode at least as fast as asked reaches the rate; 29.97 counts for 30), then a mode that covers the output before one that must be enlarged, then the larger share of the picture kept. The coordinator's rulings on the way: rate before size (no outside project ranks so; a picture at five frames a second fails its user more surely than a soft one); the NTSC pair counted as equal, which has no precedent as an equality; a camera that ignores the request is handled like every capture error (every buffer refused, the neutral frame, the window names the cause). The cost under the Mask style: an enlarged face has no more detail, and the gate mostly refuses it. A first plan for a scaler of Garim's own was dropped after its red team showed the system's route. The Windows backend's part follows in the Windows lane; Linux is unchanged while paused. Found on the way: on Windows a decoded Motion-JPEG picture may be full range while the backend reads it as limited (issue #456; to be confirmed on a camera).
- **The macOS backend scales a camera mode that does not crop (2026-12-07; #460, the macOS lane).** Merged: when the shared choice refuses a camera's list, the backend opens the mode `plan_format` picks and asks the video data output for the output's size with the scaling mode "resize, aspect fill"; a camera with a mode that crops opens exactly as before. Scaled buffers in every pixel code the backend reads pass its bounds rule; 18 runs of 300 frames at the camera's rate with no refused buffer. Not tested: a camera that was refused before (none at hand), Motion-JPEG scaled by the system, 4K, macOS 14 and 15. Issue #433 stays open for the Windows backend.
- **The maintainer's answers of 2026-12-07.** (1) The drawn mask's jitter, seen in clips of their own recordings: "별로 안거슬림": no pose filter is added, and the hand-off of the pose to the cover no longer waits on that question. (2) Budgets: "그 노트북이 언제생길지 모름. 그냥 m1기준으로 정하자 그럼": budgets are set from the development Mac (the M1); the 2018-class laptop stays unmeasured and no factor is assumed for it. The mask's draw rows get their budgets by the criterion the capture row already has (a median under a third of a 30 fps frame period on the development Mac), once measured idle and with the real mesh. (3) A development example may write the frames it observed sent into a directory its user names: "허용"; the exception is recorded in `privacy-invariants.md` (#462); the UI lane builds `replay_measure`'s export on it. (4) The finding behind #358 (on macOS 26 a capture device's class is no subclass of `AVCaptureDevice`, and its `isKindOfClass:` carries a type encoding objc2's verifier cannot parse, so a checked downcast panics in debug builds) is reported upstream, the text read by the maintainer first: madsmtm/objc2 issue 902. (5) The Windows guest's snapshot may go ("응 버려"): no merge of it fits the disk, so the guest is rebuilt small after #433's Windows part and after the evening with the camera. (6) The profile case of the mask: no recording of their own for now; openly available clips of a slow turn are used instead ("Pexels의 영상 써."; the site's terms aim at collecting for training, and a measurement on ten hand-picked clips does it no great harm, in their judgement); the measurement runs under a plan closed by its red team, with the options' numbers and the reading of the result fixed beforehand.
- **A fix for the landmark follower on turned faces was planned and withdrawn (2026-12-07).** Cause found (in scratch, on the same frames): at 45 to 60 degrees the crop made from the previous frame's landmarks passes the model's presence test on 53 % of frames, the crop from that frame's detection on 79 %; frontally the two are equal. A retry on the detection crop in the same frame raised landmarked frames from 412 to 562 of 789 on three clips. Not built: with the mask hold off no landmark model runs, so no user would see a change; it would move the figures behind the question now with the maintainer; trying the detection crop first is a cheaper order that was not weighed; most of the gain came from two clips in which a hand lies on a face; two faces with two retries cost about 42 ms of inference on the M1. Taken up again with turned faces, after the profile answer and once the drawing exists in the product.
- **`replay_measure` can write the frames it saw sent (2026-12-07; the UI lane's #464).** `--export-dir <directory> --export-max-frames <n>` (both or neither) writes each send numbered below n, exactly as the fake camera recorded it, as `<send as six digits>.bgra` (raw BGRA 1280x720); later sends are counted "past the limit" and the run stays valid. Before the pipeline starts the directory must exist, be empty and have no `.git` entry at it or above, and `GIT_DIR` / `GIT_WORK_TREE` must not be set; a refusal exits 2 and creates nothing; a work tree the walk cannot see is the user's duty, said in the help. Nothing is ever removed or overwritten; the first write error ends all writing, and the run is then NOT VALID with the cause and the count written. A directory is a whole export only together with a valid report that says 0 not written. It rests on the exception the maintainer allowed in `privacy-invariants.md` (#462). Its use, the look at frames sent under the mask hold, waits for the drawing.
- **The profile options measured on clips not seen before (2026-12-07; in scratch; plan and result each red-teamed).** The two remedies for the profile case (lower turn bounds; a test point ahead of the nose tip) had been fitted to one track of one clip. The maintainer could not record and allowed ten clips from Pexels of people turning slowly towards profile (nine people; six on a turntable in one studio; faces of 100 to 160 px between the eyes, and the same frames reduced to 44 px as a second arm). The options' numbers and the reading of the result were fixed beforehand. With today's gate none of 865 masked frames looked at by two lookers was called bare, so by the table fixed beforehand the case did not reproduce and the set supports no option. What that zero is worth: on these clips the product's yaw reads 4 to 9 degrees above a time-based yaw, and landmarks drop out past 45 degrees, so masked faces reached only 33 to 46 degrees of true turn on most passes (43 masked frames at 45 degrees and more, 2 at 50 and more): the case was barely presented, not shown absent. Of 177 further frames the gate would keep but the simple masking rule left unmasked, one drew an unsure look; four frames first reported as "a mask on the back of a head" turned out to be a second track on a hair bun, a non-face both models take for a face, whose start answer never passed, so it is blurred and never masked. The lookers, shown the nine frames of the original case among the new ones, called nine of nine bare on one sheet and five of nine on another: the case is an edge case that lookers do not judge alike. Costs measured here: the lower bounds lose 387 of 785 masked frames at 38 to 55 degrees; the forward point loses 28, and still masks four frames of the case it was fitted on. The stop of the drawing's plan stands. Put to the maintainer: wait for their own recording of a slow turn, accept the case as a stated limit of the Mask style (their explicit word needed), or take the lower bounds at that cost.
- **The Windows backend scales a camera mode that does not crop (2026-12-07; #465, the Windows lane; shared choice by the coordinator).** A camera with no mode that crops to the output is no longer refused on Windows. Its open makes today's reader first, finds through the shared choice that no mode crops, releases everything, looks the device up again and makes a second Source Reader with advanced video processing; that reader is asked for NV12 at the covering size of the camera mode's own proportions, with the range 16..235, and the size, subtype, rate, range, the native type in use and the presence of the video processor are read back; the shared centred crop takes the output. A camera that opens today gets the reader it got before. The covering size comes from a padding law measured over about 320 cells with files as sources (Windows 11 build 26300, ARM64, the software processor): 4:3 modes are asked at 1280x960, 2560x1080 at 1706x720, 1920x1200 at 1280x800; short by exactly one pixel counts as padded (that boundary was not measured). Under scaling the buffer's own pitch is required, the first unreadable sample ends the session as `FormatNotOffered`, a mode with a display aperture smaller than its frame is refused, and a mid-stream mode change keeps the session. Not yet run on a camera: the second activation right after a shut-down, the processor on a device's frames, the padding law on another build or a hardware processor; a raw mode with a range label is unmeasured; YUY2 modes are delivered as NV12 when scaled. Issue #433 stays open for the device half; the evening with the camera has its rows.
- **The mask's profile case: a second person, the cause, and a remedy measured in the real pipeline (2026-12-07; in scratch; each plan and result red-teamed).** A third arm of the measurement used three stretches of one person's own webcam (854x480, a small face), fed as the macOS product now sees such a camera (enlarged by 1.5). On the smallest face, about 16 pixels between the eyes before enlarging, 25 looked frames show the nose's apex past the mask's front edge, on at least four turns: the case is not one clip's oddity. Its cause there is a pose error: a deeply turned face is read as a moderate turn (44 to 55 degrees on a face well past 55) and then the reading collapses; frontal frames of the same face are placed well. This corrected a sentence written into ADR-0017 the same day (#467): enlarging does not make the gate refuse such faces. No value the product already computes separates the bare frames from good turned frames once thresholds are set per clip (six candidates tried); on six turntable clips the product's yaw follows a time-based yaw to about 35 degrees, reads 4 to 9 degrees high from 40 to 55, stops rising at 55 to 58 and folds past 65, and the gate's keep answer is already rare there (23 % of frames at 45 to 50 degrees of true turn, none past 60). The remedies were then run in the real pipeline (`replay_measure`, the hold forced on, only the gate's two turn bounds changed in scratch; both known cases; detector delays of 0, 20 and 60 ms): with today's bounds (keep 55, start 48.44) known bare frames were shown live and stood for up to 3.1 s; with only the start bound lowered the webcam case was still shown; with both lowered (45.47 / 38.91, and again 45.0 / 38.44) no known bare frame was shown or kept in any run. The cost of the lower bounds: under the measurement's simple masking rule about half of the frames masked today at a product yaw of 38 to 55 lose the mask; in the real pipeline the webcam face stayed masked 13.6 to 13.9 of 14.4 seconds either way, the stand bridging the turns, while a face that stays turned 40 to 50 degrees throughout is blurred instead of masked. The bound is on the product's yaw, not on the head's true turn: on clean faces a mask can start to about 33 degrees of true turn and is kept to about 37 to 41. A plan for that change of the gate is closed by its red team and waits for the maintainer's yes; the stop of the drawing's plan stands until then. A fix for the pose itself is not in sight with two people's data.
- **The mask-ready gate's turn bounds are 45 and 38.44 degrees of read turn (2026-12-07; #469).** On the maintainer's word ("응", to lowering both bounds, with the cost told). This supersedes the sentences above that say the asset and the gate's test wait for the maintainer's answer and that the plan waits for their yes. ADR-0004's amendment records the gate's values, the reason, the cost and the limit left. **Added to what must hold before the mask hold is switched on** (the entry of 2026-12-06 above): the maintainer has accepted in their own words, or a change merged and replayed through the whole pipeline has removed, the limit on turned faces recorded in ADR-0004's paragraph "The mask-ready gate's values" (a face whose turn the pose misreads can keep a mask that leaves the nose uncovered, drawn so and standing for up to 11 seconds when it is the only masked face or 1 second beside others, or held for up to 60 seconds under the face-lost setting "the last covered frame held still"; found on two people, at read turns of 39 to 44 degrees and once at 28.9) (met: accepted by the maintainer on 2026-12-07, ADR-0025); and the drawing's measurement has looked at the frames sent on both people's stretches (the first case's frames 485 to 560; the webcam person's stretches enlarged 1.5 times) with the mask that ships. The drawing's remaining slices go on meanwhile (the asset's design, the gate's nose-and-mouth test); if the limit is refused later, the asset or that test may have to change, and work done on them may be redone.
- **ADR-0025 accepted: the health mask is a rigid 3D mesh placed by the head's pose (2026-12-07; #472).** The dental shape is a mesh generated by a committed program over MediaPipe's canonical face (a derived work that keeps the Apache-2.0 notice), placed rigidly by the head's pose, and per masked face only the pose crosses to the output thread. It is drawn on the CPU in `garim-render` with a fixed light at a constant level, four sub-samples per pixel, depth per sample and blending on stored bytes, and every refusal draws the face's blur. A mask is trusted when the mask-ready gate keeps it and the detector's nose point and two mouth-corner points of that frame each lie in a pixel the mask covers fully. The maintainer answered: the limit on turned faces is accepted ("멈춰도 괜찮아 얼마나 있다고"), and so is a chin left uncovered at its lower end ("응 알아"); two shapes, the three-panel one modelled by Garim and confirmed by them before it enters; the mask's level is to follow the picture in a later slice; the mask goes as it is ("b. 지금으로"); the trust test reads the detector's nose and mouth points and the eyes are not checked ("e. 가"); MediaPipe's canonical face file is committed unmodified as the generator's input ("f. 응"); the placement constants are published as they are (confirmed 2026-12-07, "응"); question G, the eyes, answered "가" (2026-12-07): the limit is accepted (with the mask that ships an eye corner lay under the mask on up to about a fifth of masked frames on some recordings), and the rules' "the eyes stay visible by design" is replaced by "the eyes are left uncovered, though the mask's upper edge can cover the inner corners of the eyes, more often at a raised chin". Next: the asset; the trust test; the pose's hand-off to the drawing; the look at frames the product sent with the mask that ships; then the switch. **Added to what must hold before the mask hold is switched on** (the entry of 2026-12-06 above): the maintainer has answered question G of ADR-0025 (the eyes) (met 2026-12-07, "가": the limit accepted); and on frames the product sent with a mask, two lookers have marked each masked face whose eye opening the mask covers in part, and that share is within a limit the maintainer sets (until the limit is set, the switch waits). The condition on the limit on turned faces (the entry above) is met.
- **The health mask's parts on main; nothing switched on (2026-12-07).** #474: the mask's trust test, `garim_render::MaskShape::covers`: whether the mask, placed by the pose fitted to the landmarks, fully covers the pixels of the detector's nose point and two mouth-corner points; every refusal is false. #477: the dental asset (a mesh of 2,415 vertices as generated Rust source, three raw maps, its generator, MediaPipe's canonical face file committed unmodified as the generator's input, licence files) and `MaskShape::dental()`; what ships is the asset the scoring measured, and the generator reproduces it byte for byte; its `SOURCES.md` says where each constant group came from (the sheet's size and one curve knot are dimensions measured on an earlier prototype's sheet, which came from a CC BY 4.0 model; a licence audit traced the constants and found no array, texture or field of a third-party model in the generator or its outputs). #480 (the UI lane): the product's mask gate, `garim_app::pipeline::MaskReady` (built by `MaskReady::dental()`, public per ADR-0025), answers ready only when `garim_vision::mask_ready` says so and the trust test holds for the detector's nose point and two mouth-corner points of the frame, on the pose fitted to the landmarks; a refusal clears both answers, so the face is blurred or the picture stands, and a gate without a shape refuses every face; the crate's loop tests and `replay_measure` run this gate itself, not a copy; `replay_measure` marks a face the trust test refused as `:uncovered` in a row's plans column and prints `nose test refused <n>` in the gate totals. #481: a trusted face's pose travels in its frame's plan (`Observed::plan_with_poses`, `CoverInput::mask_pose`: a pose is given only for the frame the plan was made for; every path that begins a plan clears it; `CoverPlan::clear_mask_poses`), a report for a face blurred in place of its mask (`blurred_instead_of_mask`: a flag only, accepted under a `Covered` or `Holding` plan that has a Mask region), and `Cover::forget_mask_poses`. #452: the rasteriser and shading (`prepare_mask`, `draw_prepared`) on the real dental asset: a refusal writes nothing; only pixels drawn with all four sub-samples cover what is beneath; the drawn mask equals the trust test's rule at every pixel on the real mesh; `MaskShape` carries one mesh for the test and the drawing. Also: #473 (`serde_json` 1.0.157 for two advisories that failed `cargo-deny` on every pull request; a dev-dependency only), #475 (entries dated 2026-12-08 were of 2026-12-07), #476 and #479 (ADR-0025 records the new public items and that "far to near" is measured by the plan's cover-region area, not by comparing poses), #478 (the app's `source` files are the macOS lane's). Measured on the M1 under load, to be measured again idle, no budget set: the dental mask's draw takes 5.3 ms for one near face, 11.2 ms for two, 6.4 ms turned 60 degrees, and 33.6 ms for a face 16 cm from the camera (filling the frame's height); the last is far above a third of a frame period and goes to the maintainer with the idle figure. In work: the cover drawing the mask (`FrameCover::with_mask`: blurs first, then masks by region area; a face that cannot be masked is blurred in the same frame; the cover's mask slots zeroed on a new generation and when told to forget), then the app's wiring (the UI lane). The eyes are not checked by any gate. `RenderSettings::mask_hold` stays false; the conditions for the switch in the entries above stand: the look at frames the product sent with the mask that ships, the eye limit the maintainer sets, the bowed and thrown-back clip set, the 2018-class laptop never measured.
- **The health mask's hand-off complete on main; nothing switched on (2026-12-07 and 2026-12-08).** #483: `FrameCover::with_mask`: the cover draws the dental mask for the plan's Mask regions that carry a pose: the picture, every region's blur, then the masks by the plan's cover-region area (smaller first; no pose is compared); a face it cannot mask (no pose for that frame, no shape, a refusal of the rasteriser, no fully covered pixel) is blurred in the same frame and reported; an error once drawing has begun gives the neutral frame; what the cover derives from a pose (the slots and the strip) is zeroed on a new capture generation and whenever it is told to forget. #485 (the UI lane): the app hands a trusted face's pose to the output loop and the cover draws the health mask from it. For each face the product's gate answers ready, the inference thread plans `garim_vision::face_pose` of the same landmarks and frame size the gate was asked with, at the face's slot (`Observed::plan_with_poses`); the hand-off clears a plan's poses whenever the plan is shelved or returned; the output loop has the cover forget (`Cover::forget_mask_poses`) with every frame that leaves it neutral. `artwork::cover_factory` gives the cover the dental shape only when `mask_hold` is on under the Mask style, so the product's default allocates nothing for it. The cover's report that it blurred a face in place of its mask reaches `Status::published_mask_blurred`, the log's `mask_blurred` field (once per change), the window's existing "blurred" hint and `replay_measure`, whose rows gain the column `cover_blurred` and whose exported frames now carry the drawn masks. Loop tests distinguish a masked face (the detector's nose point and mouth corners are not the camera's; the frame equals what the cover draws for that pose, byte for byte) from a blurred one (no camera pixel in its whole box), and cover a landmark error, a timeout and a missing answer while a mask is drawn. #484: ADR-0025 records that the cover forgets poses whenever a frame leaves the loop neutral. Measured on the M1 at a load of about 4 (13318c2; no budget set): the cover with one dental mask at 36 cm 5.3 ms, two 11.3 ms, one face at 16 cm 25.8 ms, two such 56.1 ms; by the coordinator's estimate one face crosses a third of a frame period nearer than about 23 cm; put to the maintainer on 2026-12-07 with three options (accept; shade the interior at half resolution; a size bound in the gate), unanswered. Next, before the switch: the look at frames the product sent with the mask (its plan is closed: about 105 replays, about 1,700 sheets read by two lookers, people as the unit of every share, stop rules fixed beforehand), with it the eye limit the maintainer sets, the bowed and thrown-back clips (a search of openly licensed clips is running), and the maintainer's answers on the points the entries above name. `RenderSettings::mask_hold` stays false.
- **Productisation started beside the mask work (2026-12-08).** On the maintainer's word, work toward a first release runs beside the mask work. The maintainer delegated the release's signing arrangements, the update key, the Windows signing route and publishing to the coordinator ("니가 해"). Decided under that delegation: the first release is 0.1.0 and covers faces only (no background replacement); the macOS DMG is signed, notarised and stapled on the maintainer's Mac (Phase 5); the first Windows release is unsigned; the Windows installer registers Garim Camera (`ui-spec.md` section 10 item 6); Help is a screen of the main window. Work handed out: the macOS lane (the host requests the extension's activation; the DMG; one version source), the UI lane (the first-run view, #262, Help, strings), the Windows lane (the installer's plan), the coordinator (the updater's ADR, the release workflow, the README, the privacy statement). The Windows guest was reverted to its clean snapshot on 2026-12-08 to free 57 GB and has no tool sets until it is set up again. The look at sent frames: 90 valid replays done, the lookers' pass running. `mask_hold` stays false.
- **The look at sent frames settled; the installer's design closed; the activation probe; the open sink (2026-12-08, later the same day).** The look at frames the product sent with the mask is settled: three of its stop rules fired (a mask on the crown of a deeply bowed head, with nose and mouth not covered; masks on things that are not faces at 12.7 to 14.2 % of masked faces, 4.7 % without one clip's toy figure; the timing figures it was told slightly exceeded), so `RenderSettings::mask_hold` stays false and a rule for bowed heads and non-faces is being measured. The thrown-back head was looked at by the maintainer and is fine. The Windows installer's design closed its red team: the Inno Setup 6.7.1 engine, no pages but progress and finish, the look chosen by the maintainer from real screenshots; the signing decision waits for the Smart App Control rows on the guest. The macOS activation probe ran: a process that had not touched the camera system sees the replaced extension after 2 to 3 s, one that had listed devices first did not within 10 s, and a replacement raised no new approval prompt (ADR-0012, amendment of 2026-12-08). The camera extension's sink stays open to any local program in 0.1.0, on the maintainer's word of 2026-12-08 ("응"; ADR-0011, amendment of 2026-12-08). The update check of 0.1.0 is a manual button only (ADR-0026, accepted by the maintainer the same day; pull request #488).
- **The first run's last step merged (2026-12-08; #490, 57402c6).** Until an application has been seen reading Garim Camera once, the nobody and face-covered rows ("resting" is the tray's word, not a row of the window: `ui-spec.md`) show one sentence in the preview's strip ("회의 앱의 카메라 설정에서 Garim Camera를 골라 주세요" / "Choose Garim Camera in your meeting app's camera settings") with the strip's close button; closing lasts for the run and stores nothing. The first sighting of a reader writes a new settings key, `guide = "done"`, by a write of that one key which never replaces a file Garim could not read; it is tried once, then at hide and at exit. The settings file's rule gains its one stated exception for it. Known limits: a user whose reader count is never known sees the sentence at every launch until they close it; on Windows a reader is seen only with the window open; one sighting ends the guide; there is no way back to the sentence until Help has its page. Two strings are marked draft. 2072 app tests. (Entered by the coordinator on 2026-12-08 under the maintainer's delegation; wording to be reviewed by them.)
- **Step 1's button asks for camera access (2026-12-08; #491, 0b131dc).** `ui-spec.md`: step 1's button asks the system for camera access itself. (Entered by the coordinator on 2026-12-08 under the maintainer's delegation; wording to be reviewed by them.)
- **ADR-0026 accepted and merged; the rule on addresses (2026-12-08; #488, 14e42d0; #489, 22111dd).** ADR-0026: a manual update check that only tells; its release metadata is signed in the release workflow from an environment secret (the maintainer's "응" to both the manual press and the automatic signing). #489: the rule on addresses, and ADR-0007, ADR-0011 and ADR-0012 with the day's release decisions. (Entered by the coordinator on 2026-12-08 under the maintainer's delegation; wording to be reviewed by them.)
- **0.1.0 without a person signal: an empty room is never passed through (2026-12-08).** With no person detector, 0.1.0 sends the neutral frame for the 500 ms start-up window and then the face-lost setting (by default the whole frame strongly blurred), whether or not a face was ever seen. Put to the maintainer on 2026-12-08 as a choice: ship so and add a person detector later, or add it to 0.1.0. Not answered yet. The window's wording for that state is corrected by FR-4 (the window's row follows its picture). (Entered by the coordinator on 2026-12-08 under the maintainer's delegation; wording to be reviewed by them.)
- **Edge holds Garim's filter DLL (2026-12-08, Windows guest).** Measured on the Windows guest: Edge keeps Garim's filter DLL loaded from its first listing of cameras until that Edge instance exits. So the installer's refusal names the programs that hold the files (through Restart Manager, names only; a holder in another session is not named). (Entered by the coordinator on 2026-12-08 under the maintainer's delegation; wording to be reviewed by them.)
- **First run's step 1 and the setup view's frame (2026-12-08; #495, 8dc02da).** While the system's camera access is undecided the main screen shows one screen in place of the preview and the controls (a drawn mask, "이제 마스크를 직접 쓰지 않아도 돼요", one sentence, the button "시작하기"); the button asks the system for access itself through a new `AccessHandle` on the source (`source.rs`, by the macOS lane's leave: `status`, `request`, `set_wake`; a grant through it counts for the reader guard), and no loop starts and no camera opens until the answer; granted: the main view and its start; refused: the main view's permission panel; the tray reads "setup needed" meanwhile; the status is never polled. Windows and Linux never show it. Known limits: no progress bar or step label on macOS until step 2 exists; a permission reset while Garim runs is seen at the next launch; the illustration is the drawn mask. Three strings marked draft (`i18n/*/setup.ftl`). Hands-on row for the release sheet: press, answer the prompt, the step leaves on that answer without a second press. Three red teams (plan three rounds for steps 1 and 2 together, design two, implementation one); 2118 app tests.
- **The maintainer's choices of the evening, and the workers' limit (2026-12-08).** 0.1.0 ships without a person detector (an empty room is blurred by the face-lost setting; the detector is for 0.2.0). The tray glyphs are to be redrawn as the health mask, after the application icon is settled (the maintainer says an icon resource exists; it was not found in the repository and they were asked where it is). The three-panel mask's model is to be made again by another method. The account's weekly limit for Opus was reached in the evening (resets 2026-12-13 19:00 Asia/Seoul): no worker is started on another model, so code tasks stop where they stand until the limit resets or the maintainer changes the rule; open and unreviewed at that point: the gate of the macOS activation (two blockers open), the spike removal's last line, FR-4 (implemented, its implementation red team not run), the Windows installer's first slice (waiting for the maintainer's choice on the Microsoft runtime).
- **The macOS bundles take their version from the workspace (2026-12-08; #494, 1235db2).** `platform/macos/Config/Version.cmake` reads `version` from `[workspace.package]` of the root `Cargo.toml` instead of holding a literal, and a release build's `CFBundleVersion` is that version string (as Tauri and LuLu set it), so a tag always builds the same numbers; development builds keep the build number `build.sh` passes. `check-bundle.sh` gained `--workspace-manifest` (the host's and the extension's short version must be the workspace's; CI passes it) and `--release` (their `CFBundleVersion` too). A shell copy of the parser (`workspace-version.sh`) and `version-test.sh` keep the two parsers in agreement. The version itself stays 0.0.0 until the release branch is cut.
- **The window's row follows its picture; "resting" is the tray's word (2026-12-08; #497; specification #493).** With no application reading Garim Camera the window's table read "쉬는 중" whatever picture it showed. `window_row` lost that rule: a live loop's row is always the row of its picture, or of the last composed frame when none is held. The tray keeps its meaning (nothing is sent to anyone) through its own rule; a badge names an application only while a reader may hold frames; the first-run sentence shows on the face-covered row. The tray equals the tray before for every input but one class, on purpose (no picture held, nobody reading, a composed frame that goes "as is": the camera glyph and the bare-face warning), proved by a sweep against the old table kept in the tests. Known limits: a first-time user whose face is never found does not see the first-run sentence until it is; the specification's delayed hint (4.2) is not built. Three red teams; 2132 app tests.
- **The camera extension shed the spike's leftovers (2026-12-08; #498, 90f49dd).** It publishes only the reader count (the counters property, the delay statistics, the decoding of fed pictures and the feeder's process identifier are gone), its model string is "Garim Camera", and its placeholder is the plain neutral frame until issue #163's picture exists (`swift-cmio.md`'s clause, entered with #500 on the maintainer's word). Two script tests keep it so: the extension target's sources name no leftover, and the built executable's demangled symbols hold none (its own CI step). Hands-on on the development Mac: the model string, the client count 0→1→0, five minutes of placeholder byte for byte uniform, feed and return to the placeholder, the old tool's counters read failing. Not looked at: a conferencing app's own "frozen" notice (the release rehearsal's sheet). Earlier entries that say the spike's counters and test picture stay are superseded by this one.
- **The host asks macOS for the camera extension's activation (2026-12-08; #503, dc70039; ADR-0012's amendment of that day).** From an installed bundle in `/Applications` the host reads the extension's state at launch (bounded at 5 s) and, when a switched-on copy exists, submits the activation by itself (replace when the version strings differ, cancel when they are equal); otherwise the request comes from the user's button; outside an installed bundle nothing is submitted. `RealSource` is a gate: the capture, the reader watch and the virtual camera are made only once the launch step has ended or its 11 s limit has passed, because a process that listed devices before a replacement did not see the replaced camera within 10 s. `DriverSetupHandle` (`garim-vcam`'s shared `setup.rs`) is what the window's setup guide draws from; the guide is the UI lane's next change (FR-3), and until it merges an update-path activation that fails or needs approval is not shown. One new dependency, `objc2-system-extensions` 0.3.2 (ADR-0007's amendment). Hands-on on the development Mac: not installed: nothing submitted; update path: the host replaced an older extension build by itself, with no prompt, and fed the replaced camera; identical build: nothing replaced. Open: a first activation on a Mac without the extension (the approval prompt, "after restart"): the maintainer's trial of the first disk image on a second Mac.
- **Rules and ADRs entered on the maintainer's word (2026-12-08, night).** `licensing.md`: when a generated image may be bundled (#500; the first case is the application icon, the maintainer's image made with OpenAI's image generation and retouched; its licence audit found no conflict and one binding term, not to present output as human-made). `rust.md`: two Windows calls in `harden` that narrow the library search join the `unsafe` list (#502). ADR-0007, ADR-0018 and ADR-0019 amended for them (#504): a hook runs after the initialising function's checks and before `ort::init_from`; the code is the Windows lane's pull request on `fix/app-win-library-import-search`, whose `garim-vision` half is in. The Windows installer's engine is Inno Setup (the maintainer, that night). The about thirty pipeline tests of issue #501 that can lose a wanted pair to a real-time capture timeout stay until the UI lane's slice splits the real-time wait from `Limits::capture_timeout` (the maintainer: yes); #496's own test is fixed in #505 (next entry).
- **The late-frame test no longer depends on the runner's speed (2026-12-08; #505; issue #496 closed; tests only).** `a_frame_long_after_the_last_followed_one_starts_from_its_detection` failed once on CI because its wanted pair was replaced, in the one-slot hand-off to the output thread, by a capture timeout's pair (the capture timeout is real time; the output thread was slow). The test now holds every frame in the scripted detector and delivers the next before each release, so the inference thread is never idle. `next_matching`'s failure names `dropped_pairs`, `capture_timeouts`, the capture's dropped frames and the kind of each skipped frame. Two neighbours with the same window were closed with it. Evidence: the old body fails under a forced 1.2 s stall with the new message; the new one passes it; 200 of 200 and 100 of 100 stress runs. The other exposed tests are issue #501's.
- **Open that night:** #499 (the Windows host links the C runtime statically; CI proved on both Windows runners that the host imports no Visual C++ runtime and that the host's own switches keep ONNX Runtime's telemetry at zero events); the icon's draft pull request, which waits for the maintainer's own comment on its origin; the Windows guest's disk could not be compacted (the tool needs room for a copy) and stays powered off between rows.
- **The Windows host links the C runtime statically (2026-12-08; #499, 287a7db).** `.cargo/config.toml` sets `+crt-static` for both MSVC targets, and CI's `clippy` and `test` jobs repeat the flag on Windows (the workflow's own `RUSTFLAGS` would otherwise replace it). `scripts/check_no_vc_runtime.ps1` proves with `dumpbin` on both Windows runners that the host imports no Visual C++ runtime, with `onnxruntime.dll` as the control; `scripts/check_pwsh_blocks_parse.ps1` parses every PowerShell step of `ci.yml` and `release.yml` on each pull request. The ETW telemetry step gained a run of the host itself with the switches removed from its environment: zero telemetry events with only `main`'s own switches, on both runners. So the only binary that needs the installed Microsoft runtime is the official `onnxruntime.dll` (linker version 14.44).
- **The Windows installer's staging and its sentences (2026-12-08; #509, 94e6a80).** `platform/windows/scripts/package.ps1` stages an installation from built files and builds nothing: the host, `onnxruntime.dll`, the x86 filter and the native one (x64 or Arm64X), of `models\` only what `MANIFEST.toml` names, and the licence texts under `licenses\` at their repository paths with a generated `SOURCE.txt` (`<repository URL> <tag>`). It runs `scripts/check_no_vc_runtime.ps1` on the host, checks every static and delay-loaded import of the three kinds of binary against the staged files and a list of Windows' own modules that is exactly what `dumpbin` measured (a tripwire for an import Garim should not have, a networking DLL above all; not a guarantee), and reads from `onnxruntime.dll`'s header the Microsoft C++ runtime version the installer will require. No Microsoft runtime file is staged (maintainer, 2026-12-08: Garim ships none; the installer checks that it is installed). `installer_messages.ps1` turns `i18n/en|ko/installer.ftl` (seven draft sentences) into Inno Setup's message include and refuses anything but one-line messages. 31 script tests run in the `DirectShow filter` job on both Windows runners. Not built yet: the installer script itself (Inno Setup 6, the maintainer's choice of 2026-12-08), so nothing reaches a user; not run yet: a whole `package.ps1` run. Measured in the Windows guest: Edge and Chrome load Garim Camera's filter as soon as a page lists cameras and keep it until their last window closes, so the installer's in-use refusal will name the programs holding it.
- **On Windows, ONNX Runtime's own imports are searched only beside it and in System32 (2026-12-08; #508, c4ac426).** The vision crate's initialising function gained a hook that runs after its checks and immediately before the library is loaded (`onnx_runtime_before_load`; a failing hook is `RuntimeError::BeforeLoad` and nothing is loaded). The host passes `harden::narrow_library_import_search`, which loads `onnxruntime.dll` once per process with `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32`, and `harden` also removes the current directory from the process's library search at start-up (the two calls `rust.md` lists since #502; ADR-0007, 0018 and 0019 amended in #504). So Microsoft's C++ runtime, which Garim does not ship, is never taken from the current directory or `PATH`; a failure is the fatal detector error (kind `before-load` with the system's error code in the log, no path). Proven in CI on both Windows runners with fixtures a test builds with `rustc`: a control program shows the standard order taking a planted import from the current directory and from `PATH`, and the real function refuses both. Chosen over the process-wide `SetDefaultDllDirectories` because how Windows' own OpenGL loader finds a graphics driver's neighbours in a restricted process could not be established and no test machine has a vendor driver; that call stays recorded as later hardening. Stated limits: a module loaded earlier with its own copy of the runtime is what ONNX Runtime binds to; a library path written with `/` is refused on Windows. Owed: the `harden` tests as threads of one process on Windows, once, in the guest.
- **The maintainer's choices of 2026-12-08, late (text in #511).** The three-panel (KF94-style) mask is deferred after rounds nine and ten (a flat pattern dressed by simulation; a curved-crease construction) both scored below round eight; 0.1.0 ships with the dental mask. The name macOS shows for the bundle is "Garim" in every language; the window's Korean texts keep "가림". The application icon (pull request #512, a draft until its origin is stated on it): no visible mark in the packages that it is a generated image; `SOURCES.md` states the origin. `THIRD_PARTY.md` carries SEED Design's attribution from its NOTICE and the bundled ONNX Runtime's source (#507).
- **The macOS host bundle is complete for distribution (2026-12-08; #510, 876cbba).** `bundle-host.sh` takes the third-party licence page as an input file and one line for `SOURCE.txt` (the repository and the tag), and copies each model's `MODEL_CARD.md`; `check-bundle.sh` requires the health-mask licences and the model cards always, and with `--release` the page (rendered whole from `about.hbs`) and `SOURCE.txt` naming the tag of the bundle's own version; the plist gained the video category and the copyright line. No display name is set (the maintainer: the bundle is "Garim" in every language). Nothing that signs runs the release check yet: the release script of the next step does, and no bundle is given to anyone before it.
- **The app icon (2026-12-08; #512).** `assets/icon/`: the maintainer's image as contributed (a generated image: made with OpenAI's image generation in ChatGPT on a personal Pro account in November 2026; its blemishes removed with an assistant's tool that is no longer recorded; enlarged in Adobe Photoshop; contributed under GPL-3.0-or-later, to the extent the file is subject to copyright), one script that crops to the tile and makes every size by an exact area average, a 1024 px master, eight Windows sizes, `garim.ico`, `Garim.icns` (the tile at 824 px of the canvas: the system draws it at its own apps' size), and SOURCES with the origin, OpenAI's and Adobe's terms quoted, and a hash per file. The window's icon is the 256 px picture on Windows and Linux; on macOS the bundle's icon stands instead of egui's logo. The maintainer's statement is on the pull request (posted by the coordinator with their permission); a visible "generated" mark was declined by them. `licensing.md` gained the rule for generated images (#500) and is loaded for `assets/**` (#511). Not seen: the icon in a real Windows window; Finder's selection highlight and the Dock.
- **First run's step 2, the camera extension (2026-12-08; #515), and its usage text (#516).** After camera access the window reads the driver's state through the macOS lane's handle and shows the step it needs: install, switch on in System Settings (the pane's address by macOS version), restart Garim, restart the Mac, move to Applications, blocked, failed; or a "checking" frame bounded at 30 s after the driver's launch step. No pass opens the camera for a setup screen or the checking frame; a click remembers "open System Settings" for 10 s only. 24 strings, drafts. Looked at on a signed host on the development Mac: a working install sees no step; an update shows the checking frame and then the main view by itself. Pictures of all nine screens in both languages were made from the development example (#518 gave it the options) and shown to the maintainer. Not yet seen on a real system: the screens' behaviour after the button (an agent's look on the development Mac with the extension switched off and on, allowed by the maintainer, then their own trial on a second Mac). `i18n/en/macos-extension.ftl` holds the extension's usage text (English only; the bundle reads it from the macOS lane's change #523). Seen during that look, under a load average of 50 to 67: capture timeouts, each a grey neutral frame between blurred ones; zero in three launches of the same code that morning; to be measured against load before the rehearsal.
- **The maintainer's choices of the evening of 2026-12-08.** The orange whole-face drawing is not used any more: first run's drawing, the tray and the macOS menu bar get a mask glyph drawn as plain geometry (candidate "H", chosen from sheets; no centre fold; the setup badge at the lower right), and the same drawing goes above the headline of the seven step-2 screens. The drawing is also what the Mask style draws on a face while the health mask's hold is off (`frame_cover.rs`): it leaves the product in the change that switches the mesh on, so that the Mask style's only picture is the health mask. The band under the window's top bar and the grey strip at the bottom go (#524). The Windows setup program may fetch Microsoft's C++ runtime from Microsoft on the user's press (ADR-0010's amendment, #521; built after the first installer). The update check's opt-in is one press (#519). An agent may switch Garim Camera off and on in System Settings for the first-install look before the maintainer inspects.
- **What could not be measured (2026-12-08).** The mask's start bound on the detector's score (`gate-score-start-plan.md` in the notes): an offline simulation suggested 0.86 to start with 0.6 to keep; its red team showed the simulation does not model a refused mask's stand and late re-start, so the bound is NOT decided. The replay tool runs in real time and failed every load check under that day's load; a quiet window with the guest off and no cargo did not bring the load under 20 (the sessions themselves, a remote-desktop session). So the measurement waits for a lockstep mode of the replay tool (every frame handed to the pipeline, clocks from the frames' stamps), which follows #501's slice in the UI lane. Dropped: the `in_flight` guard for a panicking access request (the macOS and UI lanes: no platform's request can unwind).
- **The replay tool repeats byte for byte (2026-12-08; #528, #534, 2144814).** `replay_measure --lockstep` replays every frame of a clip through the real pipeline on the clip's own clock: the feeder delivers the next frame when the reader has finished the row of the one before, the reader waits until the status has counted that row, and the output limit and the loop's real wait are taken out of the machine's time, so the rows are the rule on every frame and repeat byte for byte whatever the load (shown on a 420-frame window run twice at a load of 19 to 27, and again in a release build at a load of 84); a stage that does not answer in 60 s ends the run as a stall; frames that never reached the detector are counted and make a run not valid. Example only; the product's loop is untouched.
- **The Windows telemetry step no longer fails on a session Windows already closed (2026-12-08; #531, 2686c29; issue #529 stays open).** `logman stop` of a LOGGING session that the list no longer holds is tolerated; a telemetry session that does not stop still fails the step; the decision is read from `logman query -ets`, and the failed-stop path runs against a mocked `logman` before every trace. Why Windows closes the session early is unknown.
- **The mask glyph (2026-12-08; #537, 0432021; specification #535).** The mask glyph of the tray, the menu bar and the window is a health mask with two ear loops (the maintainer's choice among sketches; no centre fold): three plain-path SVGs on a 16-unit grid (solid, hollow, solid with a state badge) and their fifteen renders, with `assets/tray/SOURCES.md` saying how they were made (coordinates written in a development session by the coding assistant, tracing no image); the window draws it above the headline of setup step 1 and of the seven step-2 screens. Not yet looked at: the real menu bar and the Windows tray.
- **The macOS release path (2026-12-08; #526, #533, #536, #540).** The host bundle carries and names the app icon (#526). One script path leads from a checkout at a tag to a signed, notarised, stapled disk image (#533): `release.sh` (signed: a clean checkout at the tag, the tag's own licence page fetched from the release workflow's run, the release check, the app signed, notarised and stapled, the image made, signed, notarised and stapled, mounted and checked again; `--unsigned`: the same checks, with a name that says it is not a release off the tag), `make-dmg.sh`, `fetch-licence-page.sh`, `notarize.sh`, `lib-identity.sh`. The release workflow builds the unsigned image and the licence page in a job `macOS disk image (unsigned)`, publishes only on a tag's push (a manual run never publishes), publishes no macOS archive, gives write permission to the publishing job alone, and begins with a job `tag check` that every other job needs, so a tag that is not `v<workspace version>` builds nothing and makes no draft (#540). Source-text tests tie the job's and the artifact's names to the fetch script and pin the guards. Proven on hosted runners by three manual runs off the tag (the image job in 4 to 6 minutes; `workspace-version.sh` on the Linux runner's GNU awk). The setup driver says at INFO how an activation request ended (#536). NOT yet run: real signing and notarising, the at-the-tag forms and the page fetch with the real `gh`: the rehearsal at a throwaway tag `v0.0.1`.
- **Capture timeouts under CPU load are the debug build's (measured 2026-12-08 on the development M1, macOS 26.6.2, main at 096226d; an external USB camera at 1280x720 and 30 Hz; the shared Mac's ambient load of 25 to 150 plus 0, 8, 16 and 32 CPU-bound processes; two runs per cell).** The RELEASE host, 60 s per run, logged 1 capture timeout in eight runs, in the first two seconds after the camera started, and none at +8, +16 or +32 processes; `dropped_pairs` and `late` stayed 0. The DEBUG host logged 0 and 0 with no added process, 8 and 1 at +8, 18 and 4 at +16, 25 and 22 at +32. The capture tool alone (300 frames): worst interval 66 to 99 ms in release at every load, against the 167 ms timeout; 152 to 414 ms in debug from +8. Each timeout sends the neutral frame for about 0.6 s (0.8 s at most; 61 measured): one late camera frame restarts the half-second grace period. So grey flashes seen with debug hosts on a loaded Mac are not the product's; looks at the picture and timing measurements use a release host. The rehearsal's gate follows: zero capture timeouts from two seconds after the first output frame to the end, earlier ones counted and written down. Holding the last sent frame on a young capture timeout was not opened (it would change ADR-0004). Not measured: a slower Mac, memory pressure, the built-in camera, a reader attached, runs longer than 60 s, an idle machine. A host started from a shell runs under the terminal's camera access; the bundle's own camera prompt has not been seen yet.
- **The Windows setup program is on main (2026-12-08; #520, 9d5cf68; ADR-0027 with #527, #532, #541).** `platform/windows/installer/garim.iss` for Inno Setup 6.7.1 builds one Setup per architecture (x64 from Windows 10 build 19044, ARM64 from build 22000) that installs into `C:\Program Files\Garim` only, registers the x86 and the native filter through the regsvr32 of each architecture, reads both registry views back before the install can no longer be rolled back, adds one Start-menu entry, starts no program and writes no log unless asked. Before it writes anything it refuses (exit 7, a token in the caller's log): another directory; an install directory, a directory under it, or a Program Files that someone other than an administrator could have made or can write; a missing or older Microsoft C++ runtime; a downgrade. `check_install.ps1` and 48 device tests run on both Windows runners in a job `installer`, which uploads the unsigned Setup of each architecture; nothing is released from it yet. The owed release-build test of #508's import search passed in the guest (9 of 9). Designed and in progress: the refusal that names the programs holding a filter (#543: the probe is Chromium's shared write open with Inno Setup's retry; measured on the guest: loaded images refuse it, Explorer and 40 of 40 fresh files pass). Designed, not built: the button that downloads Microsoft's runtime after the user's press (approved by the maintainer on 2026-12-08 with the sentence that Setup sends one HTTPS request and follows Microsoft's redirect, that Windows' proxy settings apply and certificate checks may contact the issuers' servers; measured on the guest: `aka.ms` and `download.visualstudio.microsoft.com` on port 443 and nothing else from Setup; the file is verified and run only from a directory the user cannot write, by a four-part rule for Microsoft's signature). Not built: the release workflow's Windows rows, the icon in Setup and the executable, signing. Owed by hand before a first Windows release: the pages in both languages and themes, SmartScreen and Smart App Control for an unsigned Setup, a machine that never had Visual Studio, Windows 10, a second account, the installed Garim starting and covering.
- **A detector that cannot work stops the loop (2026-12-08; #539, c81f0c0; issue #133 closed), and the short-wait tests (#542).** A detector that cannot be built, or that fails to detect on 30 frames in a row, is given up; the keeper stops that loop (the camera closes) and restarts nothing by itself; the window says "Couldn't cover faces, so the camera was turned off" (drafts in en and ko). Every frame from the first failure to the stop is neutral. Stated limits: the bound is frames, not time; a library that loads and fails every run opens the camera for about 30 frames at each "Try again".
- **The update check's module is on main with no caller and no key (2026-12-08; #530, 705b80d; ADR-0026's as-built text #538).** `crates/garim-app/src/updater`: `UpdateHandle { state(), check(Trigger::Press), set_wake(..) }`; one HTTPS GET with three headers, redirects followed by Garim under ADR-0026's rule, the minisign signature verified before anything is parsed, fixed words in the log. `KEYS` is empty, so the state is `Unavailable` and no connection or name resolution can happen. Dependencies as the ADR names them (`minisign-verify`, `ureq` pinned exactly, `rustls` with `ring`); 25 crates new in the lock, `deny.toml` unchanged, `about.toml` carries the six targets. On Windows `ring` links without a Visual C++ runtime (CI checks the library test binary). Before any key is entered: start-up drops the log events of `updater::QUIET_LOG_TARGETS`, with a test of the filter; the About row (UI lane), the `sign` job of the release workflow, and the keys (the maintainer's, with commands the coordinator prepares).
- **The mask's start bound on the detector's score: measured (2026-12-08; decided later that day, see "The mask's start bound is 0.84" below).** 250 lockstep runs (50 windows at start scores 0.60, 0.80, 0.82, 0.84, 0.86): helmet frames masked 116, 34, 0, 0, 0; stands 142, 137, 137, 135, 128; a later first mask in 0, 1, 1, 1, 3 windows. The coordinator's choice of 0.86 was withdrawn the same day after the design's red team: the "wrong masks 7 to 1" count was of labelled frames, and the same tracks start a few frames later (wrong-mask rows 203 to 200 and 55 to 43 on two clips); the cost on small faces, on clips outside the sample and on re-starts was not measured; the drop in start verdicts is steepest from 0.84 to 0.86. A second measurement is running (what those tracks are on, looked at; start scores and face widths of real faces; re-starts; unused clips; 0.88 and 0.90). The gate change, the re-look and switching the mask on (with the removal of the whole-face drawing) wait for it.
- **Open with the maintainer (2026-12-08, night):** the contrast choice of the accessibility slice (white on the brand orange is 2.94:1; keep and record, change, or fix only the focus ring and the positive badge); a day for the release rehearsal (it replaces the installed camera extension and `/Applications/Garim.app`, and the first start as an app raises the system's camera prompt).
- **The mask's start bound is 0.84 (2026-12-08; #548, f8da513; decided by the coordinator under the maintainer's delegation, to be reviewed by them).** `garim-vision`'s gate has a start bound on the detector's score beside the keep bound of 0.6: a mask starts only at 0.84 or more. The value came from a rule fixed before the numbers were read (the lowest step of 0.02 above every score at which a track that two lookers called not a face had started a mask: a helmet at 0.816 and 0.798, a dark shape at 0.824); 0.86 was withdrawn; 0.82 and 0.84 could not be told apart on the helmet frames alone. ADR-0004 carries the paragraph "The start score".
- **Sent frames looked at again at 0.84 (2026-12-08; in the coordinator's notes, not in the repository: the sheets show real people).** 400 masked face-rows drawn at random (seed 20261209) from 25,345 of lockstep runs at the product's settings, each seen by two lookers at 1x and 2x, with known-answer controls. Seen bare: no mouth, no nose; the down controls were caught only 28 to 50 % of the time, so this is "not seen", not "absent". A wrong kind by both lookers: 0.5 % at 1x and 1.0 % at 2x (13.3 % in the first look at 0.60). Eyes partly covered or covered by both: 0.5 % at 1x, 2.5 % at 2x. What remains outside every accepted limit: masks drawn on top of another detection's blur (a bowed head with a second, lower-score detection above the masked one; a large low-score box whose grown blur region holds a masked face), and one or two frames with more chin showing than the accepted lower end. Counted without pictures from the same runs (a lower bound): of 16,917 masked track-rows, 68 lie wholly inside another blurred track's grown region and 249 overlap one by more than half. The 3D mask stays off; whether to switch it on, and the limit on covered eyes (ADR-0025), are with the maintainer.
- **Setup and the uninstaller refuse while a program holds Garim's files (2026-12-08; #543, ed7b87d; ADR-0027 with #541 and #545).** The probe is a shared write open with Inno Setup's retry (Chromium's shape); a holder in the user's session is named, nobody is named from session 0, and the engine's close-applications switches are refused, also when a `/LOADINF` file sets them. Seen on a screen in Korean and English on the ARM64 guest on 2026-12-08 with a real holder's name; the uninstaller's box seen in English only.
- **Accessibility, first slice (2026-12-08; #546, f894c01).** Dialogs have names, the strip and the screen titles are announced, headings are headings. Not done: a screen reader's speech heard on a host; the contrast choice (with the maintainer).
- **The update check is reachable and still silent (2026-12-08; #550, f643f5c; #552, 5321fed; #554, #555, a102611; #557, a5521a3).** Start-up drops the log records of the HTTP client and TLS libraries; About's 버전 row has 지금 확인 with its sentence and the answer's states; the one product line that starts a check is the button's. With no key compiled in, the row is not drawn and no connection can be made. The host now imports `ws2_32.dll`, `bcrypt.dll` and `crypt32.dll` on Windows (allowed for the host alone by the packaging gate); `clippy.toml` disallows a name lookup outside the updater. Not seen on a screen: the row's states.
- **Help and the licences row (2026-12-08 and 09; #556, #559, fba1489; #561, 524d34b; #560).** Help is one scrolling page of eight headed sections, reached from a question-mark button on every main bar and a tray item; it opens no address. About has 오픈소스 라이선스 (GPL-3.0-or-later) with one sentence that names no folder, opens nothing and reads nothing. Every sentence is a draft in both languages. Not seen on a screen: the Help page, the row. 문제 진단 is not in 0.1.0. A sheet of all 204 strings and one of the 74 rule and ADR passages that wait for the maintainer's wording pass were sent to them on 2026-12-09.
- **Setup's runtime check on ARM64 (2026-12-09; #558, 3f3ee3c; #560, 926ed05).** Measured on the ARM64 guest: Microsoft's x64 redistributable alone installs the ARM64 runtime and writes the `arm64` key (its page says so), the ARM64 `onnxruntime.dll` loads, and with neither package the load fails with error 126; so the `arm64` key is enough whichever package wrote it. ADR-0027 also says how the run directory of the runtime download is removed, as built.
- **Open with the maintainer (2026-12-09):** the mask (the limit on covered eyes; switch it on now, after "no mask over a blurred region", or not in 0.1.0); the contrast choice; a copyright line in About; the folder form of the licences row; the author's name in the English window; a sentence in the rules that 0.1.0 has no person signal, so an empty room is never passed through; the wording pass; and, for the release: the GitHub environment, the tag rule and the update keys (`docs/release.md`, once the `sign` job is on main), then a day for the rehearsal.
- **The Windows setup program's runtime page (2026-12-09; #553, c3352b7).** In a run with a window, when Microsoft's Visual C++ runtime is the only thing in the way, Setup shows a page with Microsoft's address and one button; a press downloads Microsoft's installer from that address (the one request, approved 2026-12-08; measured: `aka.ms` and `download.visualstudio.microsoft.com` on 443, nothing at a second press), copies it into a directory only administrators write, verifies it there (Authenticode with no network retrieval, Microsoft's 2011 root, the signer's exact name, the version resource) and runs it; the runtime check decides the outcome. Pressed by hand on the Windows 11 ARM64 guest with CI's release Setup: the press through to a finished install, the wizard dead while Microsoft's installer runs, a cancelled Microsoft window and a second press without a request, a blocked download, the pages in Korean and English; and the rows owed from #520 and #543 (a real holder's name on screen in both languages). Changed after those rows and so not pressed by hand: the runtime check deciding whatever Microsoft's installer returns, and the engine's 13 delayed tries at removing the run directory. Not done: Windows 10, a standard user through the UAC prompt, a machine that never had Visual Studio, the uninstaller's box in Korean, the marking for deletion at restart. Known limit: a machine with a newer Garim and no runtime is told of the runtime first and refused for the downgrade at the next run.
- **Test and text tidying (2026-12-09; #564, b67bd0e; #566, 9e865ce).** The window's tests share one shape walker and one text filter (`window/test_support.rs`), with tests of their own; no product line changed. Four Korean installer sentences gained their full stop.
- **The ETW step reads the session list again (2026-12-09; #565, 076b21b; issue #529 stays open).** `logman query -ets` failed once with 0x80071068 right after two sessions were started (#529's code, on the list this time). The read is made again at most 3 more times, then the step fails as before; it sits inside the `try` whose `finally` stops the sessions. No comparable code retries a failed enumeration (PerfView, krabsetw, Chromium); Garim does because a job is not re-run into green and the retry stays fail-closed. The mechanism is not known.
- **The release workflow signs the update manifest (2026-12-09; #562, 8d8b87a; ADR-0026 precondition 1).** A job `sign`, on a tag's push only and the only one naming the environment `release`, writes `garim-update.txt` (version, the UTC day it ran, `min_reader`), signs it with minisign 2.0.0 fetched by hash, reads the joined file back the way the app splits it and verifies it with the public key file the app will compile. `publish` needs it: without a key a tag makes no draft. Every action in the file is pinned by commit; the toolchain comes from rustup. Its five steps and three scripts are held line for line by tests. `docs/release.md` states the order: this job, the maintainer's environment, tag rule and keys, the public keys in the app, the rehearsal tag `v0.0.1`, then 0.1.0. Not run: the signing step itself (no key exists); its first run is the rehearsal. The steps for making the keys were given to the maintainer on 2026-12-09.
- **Open with the maintainer, added (2026-12-09):** making the update keys (the steps were sent); whether a Windows code-signing certificate is planned.
- **The release workflow builds, tests and uploads the Windows setup programs (2026-12-09; #568, 229ed34).** A job `windows-setup` (x64, arm64) builds the camera filters and the host, runs the installer's device tests on the release Setup and uploads that very file as `archive-windows-<arch>`, which `publish` attaches; the generic Windows archives (a bare executable, no filters, no ONNX Runtime, no SOURCE.txt) are gone. No cache, no skipped step (a row without Arm64X fails), every action pinned, the host's architecture checked; text tests hold each of these and that the uploaded file is the tested one. Proven by a manual run (48164046659: both rows green cold in 17 and 21 minutes, 97 device tests each) and by installing its arm64 Setup on the guest. Not exercised: `publish` (a manual run skips it; `sign` needs the keys). The setup programs are not Authenticode-signed; what SmartScreen and Smart App Control show is not measured.
- **Rows owed from #553, done on the guest (2026-12-09).** The uninstaller's box in Korean (named and nameless holder; nothing clipped; it can open behind the holder's window: a known limit). A click during the delayed removal of the run directory is acted on once the page is usable again (measured: 0.2 s later; harmless). Not produced: Microsoft's installer returning 1618 or 1602 with the runtime present (held by test rows only).
- **Found on 2026-12-09: the measuring clips were lost to the system's temporary-file cleaner.** The 41 web clips and their manifest lived only under the session's scratch directory in `/private/tmp`; macOS emptied them at midnight. Results that existed only there were copied out to the notes, the sources are being recovered from the session's record, and clips, manifests and results are kept outside the temporary directory from now on. A measurement of "no mask over a blurred region" (two candidate rules, replayed through the real policy) ran on 18 of 88 windows only and decides nothing yet.
- **The maintainer's answers of 2026-12-09, and the update keys.** In their words: the copyright holder: "Netwalk Studio 로 하자. 내 브랜드임 https://www.netwalk.me" (one wording for the window's line under the licences row and for the macOS bundle; the author row stays 윤성훈, in the English window "Sunghoon Yoon"); the contrast choice, to "fix the light focus ring and the positive badge green, keep white on the brand orange as a recorded exception": "그래 괜찮아"; the licences row stays text-only: "그래"; a rule sentence that 0.1.0 has no person signal: "굳이" (none is added); a Windows code-signing certificate: "계획은 있는데 일단 릴리즈하고 허가받자" (the first release's setup programs are not signed); the wording pass: "나중에". The update keys: "네가 해줘": the coordinator made the GitHub environment `release` (one deployment rule, tags `v*`; no administrator bypass), two tag rulesets on `v*` (creation: repository admin only; update and deletion: nobody), and key 1 (minisign 2.0.0, Ed25519, no password; its secret went into the environment's secret unseen and the file was removed; key id ADA9FF19B9F20B0E). Key 2 (id F436E4646D6BC866) was made by the maintainer and is kept on their Mac behind their password, at their wish ("로컬에 저장하면 안돼?"), not on an offline volume; no proof signature was made, so it is unproven until used. This closes "making the update keys", "a copyright line in About", "the folder form of the licences row", "the author's name in the English window" and the contrast choice in the lists above. Still open with the maintainer: the mask (after the measurement), the wording pass, a day for the rehearsal.
- **Names and notices (2026-12-09; #571, 0c54392; #573, f74f97b; #576).** The English About names the author "Sunghoon Yoon", as the maintainer gave it; the Korean keeps 윤성훈. The macOS bundle's copyright line names Netwalk Studio (`Copyright © 2026 Netwalk Studio. GPL-3.0-or-later.`; only the holder changed; the camera extension carries no copyright string). About ends with `Copyright © 2026 Netwalk Studio` under the licences sentence: the maintainer's text, the same in both languages; the year is part of the text and a later year is added, never substituted. Open for the wording pass: IINA's line adds "et al." for others' code in a bundle; Garim's names the one holder. Still to come: the same holder in the Windows setup program and the executable's version resource (the Windows lane).
- **The lock files left a yanked serde (2026-12-09; #575, 934de75).** `serde`, `serde_core` and `serde_derive` 1.0.229 were yanked from crates.io and `cargo-deny` (yanked = deny) failed on every branch; both locks moved to 1.0.230, nothing else. The yank's reason is not stated; most likely the minimum-Rust-version mismatch of serde-rs/serde#3136; nothing points to a soundness or data bug.
- **The measuring clips are rebuilt (2026-12-09).** All 41 web clips were fetched again from the sources the recovered manifest names (every hash that was recorded matches) and cut again; 40 are proved equal to the lost ones (a window's rows and detector dump byte for byte against the kept runs); `wc-neck-a` differs in one frame's score by 0.0012 because ffmpeg's Theora decoder is not deterministic across runs, and its single-threaded decode is the reference from now. Clips, sources and their hashes live outside the temporary directory.
- **The Windows executable and Setup carry the app icon (2026-12-09; #569, a8b8970).** `garim-app`'s build script writes the icon's compiled resource itself from `assets/icon/garim.ico` (no resource compiler, no new dependency; held byte for byte against Microsoft's `rc.exe` by a synthetic fixture) and links it in; Setup, its uninstaller and the Installed-apps entry use the same icon; a device test reads the installed executable's resources. Seen on the Windows 11 ARM64 guest: the icon in Explorer, the Start menu, Installed apps, Task Manager and the taskbar, after a fresh install and at once after an upgrade. Known limits: in an Explorer window left open across an upgrade the uninstaller's file keeps Inno Setup's icon until a restart; a Korean Windows desktop is not seen; the camera privacy page's list is not seen.
- **"No mask over a blurred region": three candidates measured, none proposed (2026-12-09; the coordinator's notes, not in the repository).** Replayed through the real policy on 84 valid lockstep runs. Distrusting a mask whose box is covered by blurred regions (wholly; by half) turns floating masks into stands and breaks bounds fixed beforehand (masked rows changed 2.4 % and 4.6 %; one and five windows whose stood time grows by more than 25 % or 2 s; three and six of the six flagged sheets caught). A pre-check showed that on a bowed head the mask sits rightly and a second, lower-score detection on the same head draws the blur over it. Removing the lower-score box of a contained pair looked cheap in the row measures (0.38 % of masked rows; no added stand) but two lookers, on 69 before/after pairs, called 20 worse (the blur grows over shoulders, over most of the scene, or a face's edge leaves it), 14 better and none bare: choosing the survivor by score keeps the wrong box as often as the right one, and the row measures did not count blurred area. Masks over another detection's blur therefore remain (a lower bound of 0.4 % of masked rows wholly inside, 1.5 % by half). Whether the 3D mask is switched on for 0.1.0 is with the maintainer.
- **Contrast (2026-12-09; the maintainer's choices).** The light focus ring and the positive green are darkened to meet their thresholds; white on the brand orange stays, and so do the unselected radio's ring, the pale swatches' edge and the segmented control's chosen state, after the maintainer saw a 3:1 version and chose today's look; all are recorded as exceptions with their measured ratios and pinned by a test (`docs/design/README.md`).
- **The update keys are in the app, and the release rehearsal ran (2026-12-09; #574, 67d7b75; tag `v0.0.1` on the never-merged branch `rehearsal/0.0.1`).** The app holds its two public keys as files the release's `sign` job verifies with; About draws the update row and a press makes one real request. The rehearsal: a manual run of `release.yml` on the branch, then the tag on that run's commit (the maintainer's yes); the tag's run was green whole at its first attempt, `sign` included; the manifest fetched from the draft verifies with key 1 and not with key 2. The macOS lane built, signed and notarised the disk image on the development Mac (no prompt of any kind), installed it over the earlier build and ran it; the Windows lane installed the draft's ARM64 Setup on the guest (16 checks at 0.0.1) and removed it; the coordinator attached the image to the draft. The draft is not published. The maintainer installed the image on their own Mac (a first install): it installs and covers; About shows the update row, "확인하지 못했어요" after a press (no release exists), the licences row and the copyright line.
- **What the rehearsal found (2026-12-09).** (1) Setup after a FIRST approval of the camera extension: the window shows an unchanging "확인 중" for 15 to 20 s and then asks to reopen Garim; reopening works. It is the design meeting a measured limit (a process that has touched Core Media I/O before the extension exists for it never gains the camera: ADR-0012), reached on every first install; to be fixed before 0.1.0 (keep the host off those calls until the extension is in place; the wait says what is happening; a relaunch by Garim itself as the fallback). (2) Quit does not wait for the frame loop to stop (the keeper's stop races the process's exit), and a signal or a log-out runs none of Garim's exit path; the bounded wait on Quit is planned before 0.1.0, the signal and session-end paths after. (3) On one of three launches that replaced the camera extension, the first 3 s after the camera started were capture timeouts (the neutral picture); not reproduced. (4) Windows: the window needs OpenGL 2.0 from the driver and has no fallback; without it (a virtual machine without 3D acceleration; possibly Remote Desktop) nothing of Garim runs; a known limit for 0.1.0. (5) No agent could look at the installed app's screens (screen control cannot be granted an app this Mac's index does not list); the maintainer's capture stands for About; Help and the menu-bar glyph are not seen.
- **A trial build with the 3D mask on (2026-12-09; branch `trial/0.0.1-mask3d`, never merged or tagged).** The rehearsal's commit plus one product line (the mask hold on under the mask style), signed and notarised as a zipped app for the maintainer's own Mac, so they can see the mask before deciding whether 0.1.0 switches it on. No agent has seen its picture.
- **0.1.0 is macOS only (the maintainer, 2026-12-09).** In their words: "윈도우는 나중에 할게. 맥먼저 완성하는걸로. 하지만 확인은 안하더라도 정식에 가까운 퀄리티는 만들어놔." Release 0.1.0 publishes the macOS disk image alone; Windows is released later, and its work goes on to near-final quality meanwhile without waiting for a person's checks (section 10). What a tag's run and publishing do under this decision is in `docs/release.md`. (Entered by the coordinator on 2026-12-09; wording to be reviewed by the maintainer.)
- **What 0.1.0 still needs (2026-12-09), in this order.** (a) The first-install fix: the setup guide asks for Garim Camera first and for camera access second (#587, open; its `ui-spec.md` half is #585, open); the gate that keeps the host off the camera system until the extension is in place (the macOS lane's branch `feat/macos-gate-until-extension-in-place`, part 1 pushed; ADR-0012's amendment is #586, open), with the window's rules for it (the UI lane's second piece). (b) An orderly quit: Quit waits, bounded, for the frame loop to stop (design pending). (c) A second rehearsal, tag `v0.0.2`, by the path of the first. (d) The maintainer's first approval of the camera extension on their own Mac (an M3 Max) with that build, which is the proof (a) still lacks, and their captures of Help and of the menu-bar glyph. (e) The maintainer's decisions still open: the 3D mask (the health-mask style's hold; a trial build was given to them), the guide's new sentences, the wording pass. (f) Before the first public release, the maintainer is shown exactly what goes out. (Entered by the coordinator on 2026-12-09; wording to be reviewed by the maintainer.)
- **Merged since the entries above (2026-12-09).** (Entered by the coordinator on 2026-12-09; wording to be reviewed by the maintainer.)
  - #578 (4f83c23): Windows Setup names its publisher and copyright holder and carries its version.
  - #580 (4adb6af): a contrast test over every drawn pair; the light focus ring and the positive green meet their thresholds.
  - #582 (6c9e2fb): the rule that the identity a package states to the system is literal text, in three named places.
  - #583 (5801489): About's copyright line stands apart and the version row's label is centred; the box shown when the window fails names what follows.
  - #584 (fb50cd8): `ui-spec.md` states that box and why the window cannot be opened (OpenGL 2.0 or later, no other path).

## 10. Windows, after 0.1.0

(Entered by the coordinator on 2026-12-09; wording to be reviewed by the
maintainer.) Windows is not in 0.1.0 (the maintainer, 2026-12-09; section
9). Its work goes on to near-final quality in this order:

1. **Version resources** of the executables and of the filter DLLs.
2. **Reader demand on Windows** (ADR-0012, "Where"): two of its three
   entry conditions are met; the third, whether another process of the
   same user can write a readers record, is not checked. Precedent is
   gathered in the coordinator's notes: no comparable project verifies the
   sender (OBS on Windows and macOS, akvirtualcamera, UnityCapture,
   Microsoft's VirtualCamera sample). An amendment goes to the maintainer.
3. **A host that stays alive in the tray with no window.**
4. **A fallback where OpenGL 2.0 is missing.** Measured on 2026-12-09 on
   the ARM64 guest, three cold boots (the virtual machine's 3D setting on,
   off, on): only Windows' software OpenGL 1.1 is offered (`GDI Generic`;
   no pixel format from a driver), egui's painter refuses it, the window
   does not open and the designed box is shown; Direct3D 11 is present
   and healthy in the same boots. Why the window opened in that morning's
   boots is not found. A new graphics dependency needs an ADR and the
   maintainer's word.
5. **Camera starts Garim**: the installer writes `HostPath` and the host
   accepts `--started-by-camera` (ADR-0019, ADR-0021; the filter's half is
   on main since #256).

What cannot be checked without a real PC or a person (the Windows lane,
2026-12-09):

- **A. Hardware the guest lacks:** (1) a real camera on Windows (capture,
  formats, live cover, pacing, indicator, privacy page, a camera held by
  another app: synthetic sources only so far); (2) an x64 PC (all
  hands-on rows are Windows 11 ARM64; x64 only CI's device tests); (3)
  graphics acceleration that is reliably there (window rows, look and
  pacing of the window); (4) Windows 10 (19044 or later; no image,
  nothing measured); (5) Remote Desktop and virtual desktop sessions.
- **B. A person:** (6) the UAC prompt with an administrator's
  credentials; what UAC and SmartScreen show for the unsigned Setup;
  Smart App Control's verdict (a clean Windows 11, a real browser
  download); (7) real meeting apps (Teams, Zoom, Meet in Edge, Chrome and
  Firefox, in a call; only Edge 158 and Chrome 158 measured, by listing
  cameras); (8) a Korean Windows desktop; (9) the look on a real display
  (scaling 125, 150 and 200 %, dark mode, high DPI); (10) an upgrade
  across real versions over days.
- **C. A decision or a purchase:** (11) Authenticode signing; (12) the
  same-user question of reader demand.

A camera attached to the Windows guest turns (1), part of (7) and perhaps
(3) into agent work; the Logitech camera on the Mac can be given to the
guest for the real-camera rows.

The Windows build's limits today:

- The covered picture is sent only while Garim's window is on screen
  (reader demand is macOS only, `platform::reader_demand`): with the
  window minimised or the screen locked, a reader sees the filter's
  grey placeholder (the neutral frame), never the raw camera; closing
  the window quits Garim (by the code; the three window rows are not
  yet measured on the guest).
- The window needs OpenGL 2.0 or later from the graphics driver and has
  no fallback (`ui-spec.md`).
- Edge 158 and Chrome 158 are the only readers measured against the
  product's filter (ADR-0012); Teams and Zoom are not measured.
- Setup is not Authenticode-signed.
