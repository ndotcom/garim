---
status: "accepted"
date: 2026-11-29
decision-makers: [project owner]
consulted: [research report §10, roadmap 0.3 to 0.6, rust.md, deny.toml]
informed: [contributors]
---

# Dependency set for phases 0 to 2, a fetch script for ONNX Runtime, and instruction counts with gungraun

## Context and Problem Statement

Task 0.4 creates the workspace, and each crate must declare real
dependencies so `Cargo.lock` and `cargo deny` check something. Three hard
calls come with it: how the ONNX Runtime library reaches machines and CI
when `ort` uses `load-dynamic` and `build.rs` may not use the network; which
tool counts instructions in CI; and who may add a dependency. On
2026-11-29 `https://github.com/microsoft/onnxruntime` and its releases
return HTTP 404 (checked with `gh api` and `curl`), so anything that
fetches from GitHub releases is broken today.

## Decision Drivers

- `rust.md`: no network in `build.rs`, no git dependencies, rustls over
  openssl. `deny.toml` bans openssl and checks with `all-features = true`.
- Invariant 3: only the updater opens IP connections in the product
  (ADR-0010).
- The hot path never panics; an error becomes `Neutral`.
- Every machine runs the same pinned, checksummed library.

## Considered Options

ONNX Runtime: (1) a script outside the build fetches Microsoft's NuGet
package, pinned by version and SHA-256; (2) commit the libraries; (3)
system package managers; (4) build from source in CI; (5) `ort`'s
`download-binaries` feature.
Instruction counts: (a) gungraun, (b) iai, (c) CodSpeed, (d) none.

## Decision Outcome

**Dependencies** approved for 0.4. On 2026-11-29 a scratch project with
this set passed `cargo deny check` against the repository's `deny.toml`
(advisories, bans, licenses, sources; 569 crates). If it fails later, the
task stops: a licence exception or an advisory `ignore` is a `deny.toml`
change that needs the maintainer's approval.

| Crate | Dependencies |
| --- | --- |
| all libraries | `thiserror`, `tracing` |
| `garim-vision` | `ort = "=2.0.0-rc.15"` with `default-features = false`, `features = ["std", "load-dynamic", "tracing"]` (`tract-onnx` was approved here and removed on 2026-11-30, see "One runtime") |
| `garim-capture` | see ADR-0008 |
| `garim-app` | `eframe` (`default-features = false`, `features = ["glow", "x11", "wayland", "accesskit"]`, provisional: A4's design confirms the renderer with precedent; never `default_fonts`), `egui`, `tray-icon`, `fluent-bundle`, `anyhow`, `tracing-subscriber` (stderr only) |
| dev and bench | `proptest`, `insta`, `criterion`, `gungraun` |

Not approved here; each is decided by the design or ADR named, with
precedent: settings storage, locale detection, image decoding, file
picker, start at login, language tags and parsing `design/tokens.json`
(A4's design, serial dependency tasks); wake-from-sleep detection (phase
2's design); the tracker (A2's design: a crate or own code); the JPEG decoder and pixel
conversion (ADR at the start of A6); render crates (A3's ADR); platform
bindings (transport ADRs of 0.8, B2, B3); `cbindgen` (B2's transport
ADR); `minisign-verify` and `ureq` (phase 5, `default-features = false`,
because its default TLS roots are CDLA-Permissive-2.0, not on the allow
list). The compile-fail test of phase 2 uses a `compile_fail` doctest.

**ONNX Runtime**: option 1. One script, written in Python with the standard
library only (amended 2026-11-29; it was "one shell script (Git Bash on
Windows)"), downloads `Microsoft.ML.OnnxRuntime` 1.31.0 from
`api.nuget.org`, checks the SHA-256 written in the script, and unpacks
`runtimes/<rid>/native` into an ignored directory. A shell script would
need `curl`, `unzip`, a hash tool and a path converter on Windows, and Git
Bash on Windows on ARM is expected to run emulated and report x64 (not
checked on the guest), which would fetch the wrong library there; Python has all of these in its standard
library, and the runtime identifier is an argument on Windows. Developers
and guests need Python 3.9 or newer.
Task 0.6 writes the script and records the URL,
size and hash; S2 confirms that this version loads. `ort` with only
`load-dynamic` asks for API 17, so any runtime from 1.17 on is accepted. (At
start-up `ort` 2.0.0-rc.15 prints that it "was designed for ONNX Runtime
'1.17.x' and may have compatibility issues with" the pinned 1.31.0: its
own warning about that API level, seen in the Windows guest on
2026-12-03; the pinned runtime is the one this ADR chose.)
The code loads the library only through `ort::init_from` with an absolute
path, which returns an error; the default path panics when the library is
missing and searches by bare file name.

**One runtime** (revised 2026-11-30; it was "if loading fails, inference
runs on `tract`"). ONNX Runtime is the only inference runtime. If it cannot
be initialised, for any `RuntimeError`, there is no inference and the output
stays neutral (ADR-0004: the neutral frame lasts until the first processed
frame, which then never comes). The maintainer removed `tract` after spike
S2: the fallback served only a broken installation and a refused start
(below), both met when the application starts, and it cost a second runtime,
an agreement tolerance to maintain and clang on Windows on ARM. Intel macOS,
the report's other reason for it, was given up in ADR-0009. What S2 measured
before the removal (PR #19, at commit `b0a7dcf`): both YuNet files ran in
`ort` and in `tract` on linux-x64, linux-arm64, osx-arm64, win-x64 and
win-arm64, and the outputs agreed within `|a-b| <= 1e-4 + 5e-4*|b|`.

| Machine, 640x640, 1 thread, median of 50 | `ort` | `tract` |
| --- | --- | --- |
| Apple M1, 2023mar / 2026may | 14.7 / 14.7 ms | 15.9 / 15.8 ms |
| Windows 11 ARM64 guest on that Mac, 2023mar / 2026may | 39.7 / 39.6 ms | 67.2 / 67.8 ms |

Not verified: whether Microsoft's x86-64 build runs on a CPU without AVX2
(the report raises this for pyke's builds, section 9.11). On a machine where
it does not, Garim shows the neutral frame only. The maintainer accepted
this on 2026-11-30.

**Allocation inside a run** (approved by the maintainer on 2026-11-30).
`ort::Session::run` allocates on the Rust heap even with pre-allocated
outputs. Measured by track A2's allocation test with a counting
allocator, the run call apart from the code around it: four allocations
and two reallocations per call for YuNet's twelve outputs, and none in
Garim's code around the run. (Counted beforehand in `ort`'s source as
four: rc.15 keeps at most four outputs on the stack, `src/util/stack.rs`
L15, `session/run_options.rs` L130-140, `session/run.rs` L241-247 and
L270-282; the two reallocations are its buffers growing once each.) The
test pins both numbers, so an `ort` bump that changes them fails it and
is reviewed. ONNX
Runtime's own C++ allocations inside the run are invisible to a Rust
counting allocator. The hot-path rule (`CLAUDE.md`, `rust.md`) excepts
these, the runtime's own allocations only: Garim's code around the run
stays allocation-free.

**Telemetry** (revised 2026-11-30 after spike S2). `with_telemetry(false)`
does not stop Microsoft's 1.31.0 builds from producing telemetry: `ort`
calls `DisableTelemetryEvents` only after the environment exists. Measured
on the official binaries with that setting:

- Windows (x64 CI runner and ARM64 guest): the ETW provider
  `Microsoft.ML.ONNXRuntime` (`{3a26b1ff-7484-7484-7484-15261f42614d}`)
  emits `ProcessInfo`, `RegisterEpLibraryStart` and `RegisterEpLibraryEnd`
  per process, and `DriverInfo` on ARM64. `ProcessInfo` carries the runtime
  version, CPU model, core count and memory size. Nothing is emitted after
  environment creation, and no event carries frame data.
- macOS (network denied, temporary home): the library creates `deviceid`,
  `onnxruntime.db`, `-shm` and `-wal` under `~/Library/Application
  Support/Microsoft/DeveloperTools/.onnxruntime/`. The Linux and macOS
  libraries hold a "1DS" client and its upload address
  `https://mobile.events.data.microsoft.com/OneCollector/1.0`; the Linux
  ones also hold curl and mbedTLS. This client stays silent by itself when a
  CI variable such as `CI` or `GITHUB_ACTIONS` is set, so an ordinary CI run
  cannot see it.

Two environment variables, set to `1` before the library is loaded, switch
all of it off:

| Variable | Effect | Measured |
| --- | --- | --- |
| `ORT_DISABLE_TELEMETRY` | The documented switch for the 1DS client (ONNX Runtime `docs/Privacy.md`): no uploader, no event, no device id. Not read by the Windows ETW backend. | macOS: no file written |
| `ORT_RUNNING_UNIT_TESTS` | The Windows backend returns before it registers the ETW provider; the 1DS client latches off too. The source calls it "an internal harness signal, not a user-facing opt-out". | Windows ARM64 guest: 0 telemetry rows (4 without), 298 logging rows either way, timing unchanged |

Garim sets both on every platform, and `.with_telemetry(false)` stays.
Because the second variable is internal, every version bump of ONNX Runtime
repeats the checks under "Confirmation" and the search of the source for
other readers of `ORT_RUNNING_UNIT_TESTS` (at 1.31.1: the three telemetry
sites and tests only). If a new version stops honouring either switch, that
version is not taken.

- The one function that may call `ort::init_from` refuses to load the
  library, with `RuntimeError::TelemetrySwitch`, unless each variable is
  exactly `1`. It only reads the environment. `clippy.toml` disallows
  `ort::init` and `ort::init_from` elsewhere.
- `.cargo/config.toml` and the CI workflow set both, so tests and
  `cargo run` never start the uploader on a developer's machine.
- The product sets both as the first action of `main`, before any thread
  exists (PhotoSort does this). That code belongs to the phase 2 task that
  first calls `onnx_runtime` from the product binary (`main`; library
  code and tests of `garim-app` do not count, maintainer, 2026-12-01);
  it needs one `unsafe` call to
  `std::env::set_var`, which `rust.md` allows as an exception outside
  FFI and driver glue (approved by the maintainer on 2026-11-30). It also
  carries a test that runs
  the built program with an emptied environment and shows the switches are
  set by the program itself, and that nothing calls `ort::api()` before
  `onnx_runtime`: `ort` would then load the library from `ORT_DYLIB_PATH`
  or by bare name, outside the guard (`ort` rc.15 `src/lib.rs:226-237`).
- Two things load the library outside that function, neither in the
  product: the CI step that fetches the library resolves one symbol with
  `ctypes` and creates no environment; `scripts/ort_create_env.py` creates
  an environment with the switches removed, as the control run of the CI
  checks. It refuses to run unless `GARIM_TELEMETRY_CONTROL=1` is set, which
  only `scripts/run_offline.sh` (network denied, Linux and macOS) and the
  Windows CI step do; on Windows the network is up, the step first checks
  that the DLL holds no upload address, and the events stay in the ETW
  session.
- `clippy.toml` also disallows `ort::api`, which would load the library
  by another route. This reduces the risk and does not remove it: calls
  inside `ort` reach the same loader (`Tensor::from_array` does, through
  `ortsys!`), and a lint cannot see those. No environment can be built that
  way, and the phase 2 test above is what shows that nothing loaded the
  library before `onnx_runtime` ran.

Precedents. tallyline (`ort` rc.14, ONNX Runtime 1.31.0) sets
`ORT_DISABLE_TELEMETRY`, measures with strace and ETW, does not use the
second variable and accepts the Windows events. dawit and IncarnaMind set
`ORT_RUNNING_UNIT_TESTS` on Windows, IncarnaMind with a test that fails when
a new library stops reading it; 0c-ime sets it on every platform. Garim
follows these three, with IncarnaMind's safeguard, because invariant 3
allows no telemetry. liteparse sets the first variable lazily just before
loading; rejected here, because threads may exist by then.

**Instruction counts**: gungraun (the renamed iai-callgrind) on the Linux
CI job, failing a pull request when `Ir` rises more than 5% against the
merge base, measured in the same job. Gated benchmarks are single-threaded
pure code; inference is measured but not gated.

**Who adds them**: a worker may add a dependency or a model that an
accepted ADR names, when its brief says so, and may change `deny.toml`
once the maintainer has approved that change. Accepting this ADR amends
`orchestration.md` ("Workers"), `.claude/agents/implementer.md`, the "Ask
before" line in `CLAUDE.md` (a worker asks unless an accepted ADR names
the dependency), the checklist in `privacy-invariants.md` and
`.claude/agents/privacy-reviewer.md` (telemetry), `clippy.toml` (the two
disallowed methods, added in 0.4), and the roadmap: task
0.3 (`cbindgen` moves to B2's ADR), 0.6, 0.7 (S2) and the "ONNX Runtime
library is missing" test of phase 2, as written above.

### Consequences

- Good, because nothing in the build or the product downloads anything.
  The script contacts NuGet from developer machines and CI only.
- Bad, because `ort` is a release candidate, and NuGet has no build for
  Intel macOS or 32-bit Windows (ADR-0009).
- Bad, because the library Garim ships contains a telemetry client, and
  one of the two switches that keep it off is undocumented; the CI checks
  are what holds the promise on every version bump.
- Bad, because a broken installation of the library leaves the user with a
  neutral picture until it is reinstalled; there is no second runtime.
- Bad, because gungraun needs Valgrind and runs only on Linux.
- Bad, because the bans on `ort/download-binaries`, `tls-native` and
  `fetch-models` are not enforced by a tool until a `[bans] features`
  entry is added to `deny.toml`, which task 0.4 proposes to the maintainer.
- License consequence: every crate in the table is MIT, Apache-2.0 or
  both. ONNX Runtime is MIT with `ThirdPartyNotices.txt`; the release
  bundle carries both, and the macOS library is re-signed at release.

### Confirmation

`cargo deny check` in CI; the script fails on a hash mismatch; tests
`a_missing_switch_is_refused_before_the_loader` and, in phase 2,
`onnx_runtime_missing_ends_in_neutral`; `cargo lint` with the two
disallowed methods; the gungraun job. Telemetry, on every pull request:

- Windows x64 and ARM64: an ETW trace of the telemetry provider while the
  `ort` tests, which run the detector's model and the landmark model in one
  process, run with the switches must hold no row, and the logging
  provider at least one; a control run without the switches must hold at
  least one telemetry row.
- Linux (x64 and ARM64) and macOS (ARM64): with an emptied environment, a temporary
  home and cache directory and the network denied, the `ort` tests (the
  same two, in one process) with the switches must leave both directories empty; a control run without the
  switches must create `deviceid` at the path above (on Linux under
  `$XDG_CACHE_HOME/Microsoft/DeveloperTools/.onnxruntime/`).
- Windows also checks that the DLL does not contain the upload address. If
  a version brings the network client to Windows, that version is not taken
  until a file and registry check exists for it.

## Pros and Cons of the Options

- **NuGet script**: Cap does this with a pinned version and a SHA-256
  table, in a Node script (`node:crypto`), not a shell script; rust-lang/rust's
  `bootstrap.py` downloads its stage0 compiler and checks SHA-256 with
  Python's standard library alone
  (<https://github.com/rust-lang/rust/blob/7f04ca52bdda/src/bootstrap/bootstrap.py#L52-L81>). Bad: one more step after cloning. No second project fetching the
  NuGet package was found (searched: `ort` users with `load-dynamic`).
- **Commit the libraries**: supabase/edge-runtime does, for one platform.
  Bad: about 16 MB per platform in git, five platforms here.
- **Package managers**: screenpipe uses Homebrew on Intel Macs. Bad:
  versions differ by machine, and nothing serves the Windows guest.
- **Build from source**: murmure does. Bad: a long job whose source
  repository is the one that is gone.
- **`download-binaries`**: fetches from `cdn.pyke.io` in `build.rs`, which
  `rust.md` forbids; `ort`'s default `tls-native` pulls `native-tls`, which
  `deny.toml` bans.
- **iai**: last release 2021. **CodSpeed**: uploads results to an outside
  service. **None**: no performance gate in CI (roadmap §1).

## More Information

- Cap: <https://github.com/CapSoftware/Cap/blob/main/scripts/setup.js>;
  supabase: <https://github.com/supabase/edge-runtime/blob/main/.github/workflows/ci.yml>;
  screenpipe: <https://github.com/screenpipe/screenpipe/blob/main/.github/workflows/ort-init-smoke.yml>;
  murmure: <https://github.com/Kieirra/murmure/blob/main/.github/workflows/build-macos-intel.yml>.
- `ort` 2.0.0-rc.15 source: `ort-sys/src/version.rs` (API 17 minimum),
  `ort/src/lib.rs` (default load path panics), `environment.rs`
  (`init_from` returns `Result`; `telemetry: true`; the `with_telemetry`
  doc comment: "enabled by default in Microsoft-provided builds").
- NuGet package 1.31.0 was downloaded and inspected on 2026-11-29: it has
  osx-arm64, win-x64, win-arm64, linux-x64, linux-arm64, and no osx-x64
  or win-x86.
- Gating at 5%: rust-lang/compiler-builtins
  (<https://github.com/rust-lang/compiler-builtins/blob/master/ci/bench-icount.sh>),
  RedisJSON, Algebraeon. linera-protocol turned its job off after taking
  baselines from the wrong commit
  (<https://github.com/linera-io/linera-protocol/blob/main/.github/workflows/instruction-count-benchmarks.yml>);
  Graphite only comments and keys its baseline on tool versions.
- ONNX Runtime's source was read in the fork `ROCm/onnxruntime`, branch
  `rel-1.31.1`, commit `6af1a932e2` (`docs/Privacy.md`,
  `core/platform/telemetry_environment.h`, `telemetry_1ds.cc`,
  `windows/telemetry.cc`, `posix/device_id.cc`). Not verified: that it
  equals Microsoft's 1.31.0. In it the ETW enable callback sets the enabled
  flag from the listening session (`windows/telemetry.cc`,
  `ORT_TL_EtwEnableCallback`), so `DisableTelemetryEvents` alone can be
  undone by any listener; and a later commit, "Default native builds to 1DS
  (#32384)", may bring the network client to Windows.
- Telemetry precedents:
  <https://github.com/tallyline-sc/tallyline/blob/2045c4ca64012b6e35cf60fe7e0cc0c4ce498e3d/docs/adr/0008-onnx-runtime-telemetry.md>,
  <https://github.com/geertvandamme/dawit/blob/7d7d91caccaba6c8c6d302d549f59301d6b93bc4/src/engine/OnnxEnvironment.cpp#L20-L28>,
  <https://github.com/IncarnaMind/IncarnaMind/blob/87d4c547d34667d89c30f5ba57480a3b51ec199f/src/main/engineEnvironment.ts>,
  <https://github.com/0c-biggo/0c-ime/blob/8914ded90262d5b50a1d62d226fd9a8a9836c543/internal/neural/worker.go#L305-L313>,
  <https://github.com/duartebarbosadev/PhotoSort/blob/c71d60780bb6b9c7da13ee9663e64b8201f4fd64/src/main.rs#L18-L25>,
  <https://github.com/run-llama/liteparse/blob/820d7ded1c59168d88a3f1a8376ebae90e39012e/crates/liteparse/src/ocr/ocria/mod.rs#L216-L224>.
  The CI check follows kesha (network namespace, `sandbox-exec`, a probe)
  <https://github.com/drakulavich/kesha-voice-kit/blob/6fea01843afa3caa56c52d82c6a9df174b94583a/.github/scripts/offline.sh>
  and takes the control run and "fail if the library never loaded" from
  Natron
  <https://github.com/charlesangus/Natron/blob/244ea505aa1f0c69f5ffae6daf6fc9ddfb284555/tools/ci/local/check-no-network.sh>,
  which uses a preload shim where kesha uses a namespace.
- Not verified: why the Microsoft repository is gone; whether Windows'
  diagnostic service forwards the ETW events when they are emitted; Linux
  and Windows x64 with the switches (the CI checks measure both); the
  licence of egui's default fonts (avoided by not enabling them).
- Relates to ADR-0001, ADR-0006, ADR-0008, ADR-0009.

## Amendment, 2026-12-02: `garim-vcam` names `dirs` on Linux

`garim-vcam` names `dirs` on Linux, to find the directory of the locks
the camera helper and the transport share (ADR-0010's lock paragraph,
ADR-0022). It is the crate approved below for `garim-app`: no new
package in the root lock; the fuzz workspace's own lock gains the
same packages (`dirs`, `dirs-sys`, `option-ext`, `libredox`,
`redox_users`, `windows-sys`, each at the root lock's version and
checksum), because it depends on `garim-vcam`. The directory and the three
lock file names are defined once, in `garim-vcam`
(`helper::locks()`), and the helper's program uses that definition.
Self-approved by the coordinator under the maintainer's delegation of
2026-12-02 and listed for the maintainer.

## Amendment, 2026-12-01 (maintainer): dependencies of the tray app and window (track A4)

Approved for `garim-app`, all MIT OR Apache-2.0 unless said:
`serde` (derive) and `toml` for the settings file; `dirs` for the
per-system configuration directory; `sys-locale` for the system
language; `unic-langid` and `fluent-langneg` (already under
`fluent-bundle`) for language tags and negotiation; `zbus` (MIT;
Linux only; already under `accesskit_unix`) for the accessibility-bus
query and the tray-host check ADR-0010 describes; `serde_json` as a
dev-dependency for the design-token test; eframe's features `links`
and `clipboard` (opening the homepage in the system browser, copying
help text); and tray-icon's feature `ksni` for the Linux tray, whose
`ksni` crate is under the Unlicense: `Unlicense` joins `deny.toml`'s
allow list (a public-domain dedication, compatible with
GPL-3.0-or-later). Not approved here: `image` as a direct dependency
(eframe's `icon_data::from_png_bytes` decodes the bundled PNGs) and
`egui_kittest` (asked when a test needs it). `license-auditor`
reviews the change that adds them, with every package entering
`Cargo.lock` listed.

## Amendment, 2026-12-01 (maintainer): JPEG pictures in the app

The amendment above says eframe's PNG decoding covers the bundled
pictures. It does not: the five photograph backgrounds
(`assets/backgrounds/photos/*.jpg`) are JPEG, and eframe enables only
`image`'s `png` feature. `garim-app` decodes JPEG pictures (those
five, and a picture the user chooses) with `zune-jpeg` (MIT OR
Apache-2.0 OR Zlib), which ADR-0016 already approves for the Linux
capture backend and which is in `Cargo.lock`. `image` with its `jpeg`
feature was the alternative; it would add a second JPEG decoder to
the tree.

## Note, 2026-12-02: eframe's `links` feature is not used

The amendment of 2026-12-01 approved eframe's features `links` and
`clipboard` for `garim-app`. Neither is turned on. Read in the source of
`webbrowser` 1.2.8, which `links` brings: it does not hand an address to
the system's handler for that address; it sends every address to the web
browser (macOS: to the application that handles `https`,
`src/macos.rs:20-21, 60, 98-113`; Windows: to the command line of the
`http` protocol, `src/windows.rs:51-58, 88-89, 130-148`), so a `mailto:`
address opens in the browser and the camera-privacy panes of macOS and
Windows cannot be opened through it; and it adds 24 packages to
`Cargo.lock`. It opens no connection itself. The About screen shows the
homepage and the e-mail address as plain text until Garim has its own
opener (issue #220), which is decided separately: it needs the
maintainer's word on one `unsafe` call on Windows and a dependency line
on macOS. The approval stays as it was given; this note records why it
is unused.

## Amendment, 2026-12-02: the address opener's dependency lines (issue #220)

`garim-app` names two crates directly that are already in the lock file
through the tray: `objc2-app-kit` with the feature `NSWorkspace`, and
`objc2-foundation` with `NSURL` (at 0.3.2 the first declares
`Zlib OR Apache-2.0 OR MIT`, the second `MIT`; each offers MIT). On macOS
`NSWorkspace::sharedWorkspace().openURL(..)` is a safe function there
(Apple: callable from any thread), so opening the camera-privacy
settings page, the homepage and a `mailto:` address needs no `unsafe`.
No new package enters the lock. On Windows the same is one
`ShellExecuteW` call through `windows-sys` (already a dependency; the
features `Win32_UI_Shell`, `Win32_UI_WindowsAndMessaging` and
`Win32_System_Com` join; the last for the COM initialise and
uninitialise calls `rust.md` requires around the one `ShellExecuteW`
call, added on 2026-12-02: a feature of the same crate, no new package;
`Win32_System_StationsAndDesktops` joins for the two read-only calls
that say whether the window station is visible before the sixth
exception's message box, issue #262, the same day),
which is the fifth `unsafe` exception of `.claude/rules/rust.md`. Linux
opens nothing until ADR-0010's rule for child processes is met. The
addresses are a closed list of constants; a failure is one warning line
and nothing else (no retry, no other address). Entered on the
maintainer's word of 2026-12-02 to proceed, its wording to be reviewed
by them. Precedents, read by lane A4 (pinned in the pull request that
builds the opener): Chromium calls `ShellExecuteA` and Electron
`ShellExecuteExW`, each on a worker thread that initialises COM
(`chrome/browser/platform_util_win.cc` at 383fbde;
`shell/common/platform_util_win.cc` at c5eff10, whose comment gives the
reason: such calls "can block for an unbounded amount of time inside
the OS"); Garim calls `ShellExecuteW`, the same family; Chromium,
Signal, OBS and Firefox open the same settings pages by address.

## Amendment, 2026-12-08: two more addresses, and the macOS host's system-extension binding

- **Two addresses join the closed list.** The address opener's list
  (the amendment of 2026-12-02 above, and the fifth `unsafe` exception
  of `.claude/rules/rust.md`) gains two constants: the System Settings
  pane of the camera extension's switch, and the GitHub releases page
  `https://github.com/ndotcom/garim/releases/latest`. The list is then
  the camera-privacy settings page, the System Settings pane of the
  camera extension's switch, the homepage, `mailto:` the e-mail address
  and the GitHub releases page. Both are constants in the binary, as
  before; nothing is built from input or read from a file. Approved by
  the maintainer on 2026-12-08: asked whether `rust.md`'s closed list of
  addresses the app may open may gain these two, they answered "응".
- **A dependency for the macOS host.** `objc2-system-extensions` 0.3.2
  (`std`, `dispatch2`), macOS, `garim-vcam`: the host's read of the
  camera extension's state and its activation request; `garim-vcam`
  uses `objc2` and `objc2-foundation` directly (already listed for
  capture). Licence as its metadata states (Zlib OR Apache-2.0 OR MIT),
  audited on the pull request that adds it; `cargo deny` green with no
  `deny.toml` change. Precedents: three Rust programs submit the
  activation request with this crate (videorc, streamlib, DefGuard);
  the details are in the macOS lane's design. Self-approved by the
  coordinator under the maintainer's delegation of 2026-12-02 and listed
  for the maintainer.

## Amendment, 2026-12-08: a hook runs before the library is loaded (Windows import search)

"The code loads the library only through `ort::init_from` with an absolute
path" stays true of `ort`, with one step before it. The one initialising
function in `garim-vision` takes a hook, a plain function pointer
(`onnx_runtime_before_load`; `onnx_runtime` passes one that does nothing).
After the function's own checks (both telemetry switches read `1`, the path
is absolute, the file exists) and immediately before `ort::init_from`, it
calls the hook with the same path. A hook that fails is
`RuntimeError::BeforeLoad`: `ort` is not called, nothing is loaded, and the
output stays neutral as for any `RuntimeError`.

On Windows the host passes `harden`'s function, which loads the library
itself once with `LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR |
LOAD_LIBRARY_SEARCH_SYSTEM32` and keeps the handle, so `ort::init_from`
receives a module that is already loaded and whose imports were searched
only beside it and in the system directory (ADR-0018's and ADR-0019's
amendments of this day; the `unsafe` exception is `rust.md`'s, approved by
the maintainer on 2026-12-08). On other systems the hook does nothing.
`garim-vision` itself stays free of platform code and of `unsafe`. The
library is still loaded only when both switches are set: the hook runs
after that check, inside the same lock.

## Amendment, 2026-12-14: the CoreML execution provider, for one model

**What changes.** The `ort` dependency gains its feature `coreml` (the root
`Cargo.toml`; no package is added: `Cargo.lock` is unchanged, and with
`load-dynamic` nothing is downloaded or linked for it). The feature is on
for every target; whether the provider exists is a property of the ONNX
Runtime library that is loaded, and only the macOS layout ever asks for it.
ONNX Runtime is still initialised in one place, behind the two environment
switches, with telemetry off; the provider is registered on the session of
ONE model, the background effect's multiclass segmenter (ADR-0028's
amendment of this day), and on no other.

**How the provider is asked.** As an MLProgram, compute units CPU and GPU
(measured: no slow first run and no more than 0.4 % of frames without a
matte at 30 fps, also under a GPU or a CPU load), with a cache directory,
and with the provider's failure made an error: a library that has no
CoreML provider, or one that refuses the model, fails the build instead of
giving a session that silently runs on the CPU, where this model is too
slow (ADR-0028). The pipeline then falls back to the landscape model on
the CPU. Never hard-require a GPU: that rule holds, because the fall-back
is the model that needs none.

**What is written to disk** (a new allowance under "No network, no
persistence"; the maintainer, 2026-12-14, to the sentence then shown: "응
승인"; the rule file's wording is in `privacy-invariants.md`, review item
2). Without a cache directory every session build added about 16 MB to a
cache of Apple's runtime that nothing prunes; with one the growth stops and
a later preparation takes about a third of the time. The directory is
Garim's own, under its cache directory, and its entry's name carries the
model's hash, the format, the compute units and the versions of the pinned
runtime, of the `ort` crate and of Garim, because the runtime's own key for
a cached model is its tensor names only, which two different models can
share. `garim-vision` receives a path and hands it to the runtime; all file
work (the name, the private directories, the sweep of other entries, the
removal after a failed build) is `garim-app`'s `platform` module's.

**What the CI checks prove and do not.** The telemetry job runs one test
binary with an empty home and cache and its control, as before; the CoreML
tests are another binary and are not in it. ONNX Runtime's telemetry is a
property of the environment, not of an execution provider, so what that job
proves is unchanged by a provider. The macOS job runs the CoreML tests with
a switch that turns "the session did not build" from a skip into a failure,
so that a library or a runner on which the path cannot run is seen; on the
other systems the same tests print why they are skipped.

**Stated limits.** A present but damaged model file costs one failed build
at every run before the landscape model takes over (the start looks only
whether the file exists; its hash is checked at the build). A library
without the provider fails twice (the one retry) before the fall-back. Two
preparations at once share one entry and may both fail, and the run then
falls back. Apple's own cache is named for the process and is not Garim's
to remove. The preparation bound of 5 s covers the whole build (reading and
hashing the model, the sweep, up to two builds) and is confirmed on the
test build before this change leaves draft.

## Amendment, 2026-12-15: when the CoreML session is built

The background effect now starts on the landscape model and switches to
the multiclass model when its session is ready (ADR-0028's amendment of
this day; the maintainer's decision of 2026-12-14). For this record that
changes three things said above.

**Which thread builds.** The session with the CoreML provider is built and
prepared on a thread of its own (one per loop), not on the thread that runs
it, and is then handed to that thread. `ort` declares its session, run
options and tensors `Send` (2.0.0-rc.15: `session/mod.rs`,
`session/run_options.rs`, `value/mod.rs`); whether the CoreML provider
tolerates it at run time the source does not say, so a test builds and
prepares a real session on one thread, runs it on another and compares the
output with a session built and run on one thread (equal, bit for bit, on
the development Mac; the macOS job runs the same test with the switch that
fails where the session does not build).

**How often.** A session is built at each opening of the effect's stage
and again after a counted failure of a multiclass run, so the file work of
one build (the entry made, other entries swept, the entry removed after a
failed build, at most two builds) can happen several times in a run; it
is one build at a time for a source, so two preparations no longer share
an entry.

**The bound.** No frame waits for a build any more, so the preparation
bound of 5 s bounds nothing in the product; it and the state it belonged to
are removed in a following change (ADR-0028). A build that never returns
leaves one waiting thread and the landscape model.

## Amendment, 2026-12-14: the maker's GitHub address joins the closed list

The address opener's list (the amendments of 2026-12-02 and 2026-12-08
above, and the fifth `unsafe` exception of `.claude/rules/rust.md`) gains
one constant: the maker's GitHub address, `https://github.com/ndotcom`,
shown in the 만든이 screen beside the homepage and the e-mail address. The
list is then the camera-privacy settings page, the System Settings pane of
the camera extension's switch, the homepage, `mailto:` the e-mail address,
the GitHub releases page and the maker's GitHub address. It is a constant
in the binary, as the others; nothing is built from input or read from a
file. The maintainer, 2026-12-14, asked whether that address in 만든이 is
text only or opens: "열리게".

