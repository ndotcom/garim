# Engineering rules (always loaded)

How work is done in this repo. The stages every task goes through are in
`workflow.md`, who does them in `orchestration.md`. Privacy rules are in
`privacy-invariants.md`; language rules in `rust.md` / `swift-cmio.md` /
`windows-dshow.md`.

## Order of work

1. **Read before writing.** Open the module you are changing and its tests,
   and the matching report section (`reports/*.md`) when the change touches
   a model, driver or policy decision. Do not re-derive what is written there.
2. **Plan, design, implement, each followed by a red team**
   (`workflow.md`). No change skips a stage; a small change has short
   stages.
3. **Test first for behaviour.** For a bug: write the failing test that
   reproduces it, see it fail, then fix. For a feature: write the narrowest
   test that pins the contract, then implement until it passes. Vision/render
   features additionally need the two mandatory failure-mode tests from
   `privacy-invariants.md`.
4. **Implement the smallest change that passes**, then remove what the test
   did not need. No speculative traits, generics, feature flags or config
   knobs for a single caller. Three similar lines beat a premature
   abstraction; extract when the third real caller appears.
5. **Verify before you say it is done.** Run `/check` (fmt, lint, narrowest
   tests, then the crate's tests). "Should work" is not a status; paste the
   command and its result. If something could not be run (no camera, no
   GPU, wrong OS), say so explicitly.
6. **Self-review the diff** with the checklist at the bottom before handing
   off. Read it as a reviewer who has not seen the conversation.

## Precedent before judgement

When a point is ambiguous or hard to judge, research how other projects
handled it before deciding. This is required every time, by the
orchestrator and by workers; a hard call is never settled from memory, by
guess, or by picking the first thing that works.

- It applies when two reasonable designs compete, a platform or API
  behaves in a way the documentation does not settle, a default value or a
  threshold has to be chosen, a UI convention is in question, or the rules,
  ADRs and `reports/` do not answer the question.
- Look first in `reports/` and `research_notes/`. If they do not answer,
  look outside: the source, issue trackers and design notes of comparable
  projects (virtual cameras, video filters, the projects named in the
  reports), and the platform vendor's documentation. Read the code or the
  primary source, not a summary of it.
- Find at least two independent precedents where they exist, and say where
  they disagree.
- Write the result where the decision is recorded (the plan, the design,
  or the ADR's "Considered Options"): what was unclear, each precedent
  with a link and what it does, which one Garim follows and why. "No
  precedent found" is a result only with the searches that were tried.
- Precedent informs the decision; it does not override the invariants in
  `privacy-invariants.md` or a licence. Reading is free; copying code
  follows `licensing.md` (compatible licence, header kept, listed in
  `THIRD_PARTY.md`). From a project with an incompatible licence, take the
  idea in your own words and nothing else.
- A worker that meets such a point mid-task researches it, or stops and
  reports it if the answer would change the design. It does not guess and
  carry on.

## Design

- One crate, one job (see layout in CLAUDE.md). Dependencies point inward:
  `garim-app` -> `garim-vcam`/`garim-render`/`garim-vision`/`garim-capture`
  -> `garim-core`.
  `garim-core` depends on no platform or ML crate.
- Platform differences live behind traits in `garim-vcam`
  (`VirtualCamera`, `CameraUsageMonitor`) and behind the capture trait in
  `garim-capture`, whose backends are per system (ADR-0013); the rest of
  the code never sees `cfg(target_os)`, except `garim-app`'s modules
  `harden` (ADR-0018), `install` (ADR-0019) and `platform` (the
  per-system code of the tray app and window, track A4), approved by
  the maintainer on 2026-12-01.
- Frame data flows through explicit types (`Frame`, `Mask`, `FacePose`,
  `CoverRegion`), never through tuples or `Vec<f32>` with implied layout.
  Pixel formats and strides are fields, not conventions.
- Time comes in as a parameter (`Instant`/`Duration`), never read inside
  policy code, so the state machine is testable without sleeping.
- Errors carry what the caller needs to decide (which stage, recoverable or
  not). The hot path never panics; a panic in inference is caught at the
  thread boundary and becomes a transition to `Neutral`; a panic on the
  background model's own thread is caught around each of its steps and
  is a fault of that model: the frame is drawn as having no matte; a
  panic that ends that thread closes the stage, with no matte too
  (ADR-0028; maintainer, 2026-12-11).
- Names say what, not how: `cover_region_for(track)` not
  `compute_bbox_v2`. No abbreviations beyond `fps`, `roi`, `bgr`, `uv`.
- Functions fit on a screen (~40 lines). If a function needs a comment to
  separate its parts, split it.
- Public surface is minimal: `pub(crate)` by default, `pub` only for the
  crate's declared API, every `pub` item documented with its contract and
  failure modes.

## Testing strategy

- Unit tests for pure logic (state machine transitions, geometry, colour
  math, IPC encoding). Use `proptest` for geometry/colour invariants
  (e.g. cover region always contains the detection box; Procrustes
  round-trips a known pose within tolerance).
- Golden tests (`insta`) for rendered output with a numeric tolerance, on
  synthetic fixtures only (`tests/fixtures/SOURCES.md`).
- Integration tests feed recorded synthetic frame sequences through the
  whole pipeline and assert coverage on every output frame.
- IPC and file parsers (driver ring header, update manifest,
  `MANIFEST.toml`, the reader of the user's own picture) get
  `cargo fuzz` targets; they read data from other processes, the
  network or a file the user picked.
- Benchmarks (`criterion`) for every hot-path function with a budget in
  `crates/garim-core/benches/BUDGETS.md`; a change that regresses a budget
  does not merge without a decision.
- Tests are deterministic: no sleeps, no real camera, no network, no clock.
  One exception (maintainer, 2026-12-16: "승인", to this sentence as it
  was shown to them): where the thing under test is that a value IS the
  system's time, a test may read the clock by ordered reads only
  (before ≤ value ≤ after); it never sleeps and never bounds the time
  that passed. A clock reading used only to make a temporary name, on
  which no assertion rests, is allowed too. So is a clock reading used
  only as an origin to which the test adds chosen durations, on which
  no assertion rests (maintainer, 2026-12-29: "셋다 권장으로", to this
  sentence as it was shown to them: std offers no other way to make an
  `Instant`).
  Flaky tests are fixed or deleted the same day, never retried into green.

## How often to build and test (maintainer, 2026-12-15)

The maintainer asked whether every task needs its own build and whether
several could share one ("문서화도 필요해 보여", after the answer below).
What was unclear: how much to run, by whom, and when. Precedents, read
at the source: rust-lang/rust tells contributors to run `x check` while
working and leaves the full suite to the merge queue ("it would take too
many resources to run the full test suite for each commit on every PR",
rustc-dev-guide, tests/ci); Servo and Tokio have authors run the tests
of the area they changed and leave the rest to CI; rust-analyzer, the
other way, expects the whole `cargo test` before a push. rust-lang
batches small low-risk pull requests into one tested "rollup" and keeps
risky ones out (`rollup=never`; forge.rust-lang.org/release/rollups);
a failed batch has to be split by hand, and batching pays only "when
most pull requests pass" (Mergify's batches page). sccache does not
cache a workspace's own incremental crates and needs matching absolute
paths (its `docs/Rust.md`), and the rustc guide calls a build directory
shared between checkouts "not recommended". Cargo's own default is
incremental compilation on for local work; CI guides turn it off
(Swatinem/rust-cache). Garim follows rust-lang for the inner loop and
rust-analyzer for one whole run before a merge, because a value one
crate mirrors from another has been missed by narrow tests (#608).

- **Per piece of a task: the narrowest test.** Written first, seen
  failing, then passing (`cargo nextest run -p <crate> -E 'test(x)'`).
  This is not what makes work slow and is never batched away.
- **By the author, once, at the end of a task:** `cargo fmt --all
  --check`, `cargo lint`, and the tests of the crates it changed and of
  the crates that depend on them (`cargo nextest run -E
  'rdeps(<crate>)'`). Not the whole workspace.
- **By the orchestrator, once per pull request, at the head that will
  merge (main merged in):** the whole workspace's tests, with the
  output saved and read for failures, leaks and slow tests. This is the
  one local whole run; it is not repeated by the worker before it or by
  a reviewer after it. A reviewer agent reads; it does not build
  (`workflow.md`). With it goes what a lane needs once per pull request
  for code the Mac does not otherwise compile (the Windows-target lint).
  When main moves again before the merge, the run is repeated only if
  the new commits touch a crate the change touches or depends on.
  Where a lane's code builds only on its system, that lane's whole run
  is in its guest's standing tree; a change that touches nothing cargo
  builds has its lane's own checks instead (script tests, shellcheck,
  the filter's build and tests); and what cannot be run locally at all
  is first run by CI, which the pull request says.
- **CI is the gate**, on every system; a pull request merges on a real
  `ci-ok` at its exact head.
- **One build tree per lane, kept.** A worker builds in its lane's
  standing worktree (the branch checked out there), not in a fresh
  worktree with an empty `target`: a cold build costs about a quarter of
  an hour and several gigabytes, and was the largest loss measured on
  2026-12-15. A fresh worktree is for reading, for docs, and for work
  that must not disturb the standing one. Build output is removed when
  the disk needs it (`orchestration.md`), not as a habit.
- **One compiling cargo at a time on the development Mac**, by explicit
  hand-over between sessions; the shorter runs above are what keep the
  queue short.
- **Small changes of one kind go together.** Several docs or rule
  edits, or several small fixes of one lane with no bearing on the
  cover policy, are put into one branch and verified once. A change
  that could let a face through uncovered, a new dependency, a driver
  or IPC change (every change under a platform driver's sources, and an
  installer change that alters what is installed or registered) is
  never batched with others: when a batch fails, its
  cause must be found by splitting it.
- Incremental compilation locally: off today; a lane may measure it on
  in its standing tree and report the times and the disk it costs
  before it becomes the default.

## Performance method

- Measure first (`/bench`), change second, measure again. No optimisation
  without a before/after number in the PR.
- Prefer algorithmic wins (lower inference resolution, frame skipping with
  mask reuse, motion gating) over micro-optimisation; SIMD and `unsafe` only
  after a profile (`cargo flamegraph`) names the hot spot.
- Allocation in the per-frame path, outside the two exceptions `rust.md`
  names, is a bug: reuse buffers passed in as
  `&mut`. Check with `cargo nextest run` under `RUSTFLAGS=-Zsanitizer` is
  not available on stable, so use the allocation-counting test harness in
  `garim-core/tests/alloc.rs` once it exists.

## Debugging

- Reproduce with a test or a recorded fixture before changing code.
- Add `tracing` spans/events at stage boundaries (capture, detect, track,
  segment, pose, render, output) with timings; never log pixels or
  landmarks. Debug exports are explicit, user-triggered and off by default.
- When a fix is "try this", stop and find the cause; a guess that passes is
  not a fix.

## Development with a real camera

The premise (maintainer, 2026-12-03): Garim is developed on machines
that hold nothing private. The development Mac and the test guests are
treated as clean machines, and what a camera there sees is not treated
as personal data to be guarded. A session that is ever run on a machine
for which this is not true says so before it opens a camera.

On that premise an agent in any lane works with a real camera as freely
as with a synthetic clip, without asking:

- It may open any camera, stream from it, and look at its picture, raw
  or covered, with whoever and whatever is in view, as often as the work
  needs. A picture an agent looks at is sent to the model provider; the
  maintainer knows this and accepts it for these machines.
- It may record frames and clips and keep them in a scratch directory
  outside the repository for as long as the work needs them (measuring
  the detector, comparing before and after, reproducing a fault), and
  it removes them when that work is done.
- Development tools that open a camera need no switch and no
  permission. Where a tool still asks for the variable
  `GARIM_OPEN_REAL_CAMERA`, an agent sets it; such a check may be
  removed when the tool is next changed.
- It may use published benchmark images and clips for measurement,
  kept outside the repository; what may be downloaded follows each
  set's licence (`licensing.md`), and nothing of it is bundled.
- It may download a model file, a data set or a user-level tool that a
  measurement needs, on its own judgement and without asking, into a
  scratch directory outside the repository (maintainer, 2026-12-04:
  "이런 류의 측정 판단은 나의 허락 필요없음"). Each is recorded where
  the measurement is reported, with its source, revision, size, hash
  and licence. This is for measuring: a model is bundled only when an
  accepted ADR names it (`licensing.md`), and nothing is installed
  system-wide.
- On the development Mac an agent may change system settings and click
  system permission and approval prompts (Garim's camera prompt, the
  camera extension's approval) where the work needs it. An agent types
  no password, so a step that asks for one waits for the maintainer:
  when a click of an agent's raises a password or Touch ID dialog, the
  agent cancels that dialog and sees that it is gone before it does
  anything else, and says so; a dialog left up is a switch waiting for
  whoever next types the password (on 2026-12-09 one was left, and the
  maintainer's password completed that click 31 hours later;
  maintainer, 2026-12-11: "응"); a
  protection of the system is switched off only after the maintainer
  has been told which one; what was changed is recorded where the run
  is reported.

Two things are not development controls and stay:

- A picture of a real person does not go into the repository, its
  fixtures or snapshots, an issue or a pull request. The repository is
  public, and its fixtures are synthetic or CC0 (`testing.md`,
  `tests/fixtures/SOURCES.md`).
  This guards what a development camera sees and what a recording
  holds. A demonstration picture is a different case (maintainer,
  2026-12-28: "공개 저장소에 실제 사람의 사진을 넣지 않는다 <- 이건
  안전장치고, 데모이미지에서는 다른 경우라 생각해"; entered by the
  coordinator that day; wording to be reviewed by them): the README's
  and the documents' pictures may show a person from a stock photograph
  whose licence allows modified copies to be redistributed, with
  Garim's cover drawn over the face, under `licensing.md`, "Pictures in
  documents". Never a picture from a development camera or recording,
  and never such a person with the face uncovered.
- All of this is about development. The product still never stores or
  sends a frame and never logs pixels (`privacy-invariants.md`).

## Documentation and comments

- Module-level doc comment states the module's job and invariants.
- Comments explain *why* (a constraint, a trade-off, a link to the report or
  ADR), not *what* the code does. No change-history narration
  ("previously", "now we").
- TODOs carry an issue link or an ADR number; bare `TODO` does not merge.
- User-visible strings go through `fluent` (`i18n/<locale>/*.ftl`, `en` is
  the source and fallback); no literal UI text in code, no string
  concatenation. The UI follows the system language and falls back to
  English (see `docs/ui-spec.md` section 8).
  The usage descriptions macOS reads from the host bundle are generated
  from the fluent files when the bundle is assembled
  (`platform/macos/scripts/bundle-host.sh`).
  Exception, approved by the maintainer on 2026-11-30, for spike S1 only:
  the log lines of `platform/macos/ContainerApp` (a command-line tool with
  no window, replaced by lane B1's host) and its
  `NSSystemExtensionUsageDescription`, which macOS reads from the bundle.
  A second exception (entered by the coordinator on 2026-12-09 under the
  maintainer's delegation; to be reviewed by them): the identity a
  package states about itself to the operating system, where the system
  reads one fixed value from the file and offers no per-language table
  that Garim uses: the product's name, the camera's name ("Garim
  Camera", the name every application lists the virtual camera under;
  added 2026-12-09 for the camera filters' own files, to be reviewed
  with the rest), the holder's name ("Netwalk
  Studio", the maintainer's decision of 2026-12-09), the copyright line,
  the homepage's address and the version. They are proper names, digits
  and a legal line, the same in every language. The places: the macOS
  bundle's `NSHumanReadableCopyright` (`platform/macos/HostApp/Info.plist.in`),
  the Windows setup program's `AppName`, `AppPublisher`, `AppPublisherURL`
  and `AppCopyright` (`platform/windows/installer/garim.iss`), and the
  version resource of the Windows executables and of the camera
  filters' DLLs. A sentence, a label or
  anything that reads differently in Korean is not covered and goes
  through `fluent`.

## Self-review checklist

1. Does every new error path go to `Neutral` or `Holding` rather than pass
   the raw frame? Point to the transition (cover policy, ADR-0004).
2. Does the diff do only what was asked? Remove drive-by changes.
3. Are the tests the narrowest that prove the behaviour, and do they fail
   without the change?
4. Any new `pub`, dependency, model or IPC change? Then an ADR exists or is
   proposed.
5. Any `unwrap`, `clone` of a frame, allocation in the hot path, or
   `cfg(target_os)` outside `garim-vcam`, `garim-capture`'s backends and
   `garim-app`'s `harden`, `install` and `platform` modules?
6. Would a reader at HEAD understand this without the conversation?
7. Was any hard call made along the way? Then the precedents are cited
   where the decision is recorded ("Precedent before judgement").
