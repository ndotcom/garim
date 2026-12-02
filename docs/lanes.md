# Lanes

Who works on what while development runs as several sessions
(`.claude/rules/orchestration.md`, "Lanes"). The coordinator keeps this
file current.

| Lane | Session | Owns | Test machine |
| --- | --- | --- | --- |
| Coordinator | `garim-d6` | Shared files (see the rule); hands-on sessions with the maintainer. Until they merge, also the two tasks in flight when the macOS lane moved out: K1c-1 and the `tests/source.rs` flake fix, with `crates/garim-app/src/source.rs`, `crates/garim-app/tests/source.rs` and `crates/garim-app/tests/source/` | The Mac |
| macOS (its own session since 2026-12-02, by the maintainer's decision of that day: the session that held the Linux lane until its pause; the hand-over note is with the coordinator's notes) | `garim-c5` | `platform/macos`; `crates/garim-capture/src/macos`; phase 2's loop on macOS; and, once the coordinator's two tasks in flight have merged, `crates/garim-app/src/source.rs`, `crates/garim-app/tests/source.rs` and `crates/garim-app/tests/source/` (the real loop source) | The Mac |
| Windows | `garim-50` | `platform/windows`; `crates/garim-capture/src/windows`; `garim-vcam`'s Windows side; `scripts/run_spike_s3_windows.ps1` and its two test scripts | The Windows guest |
| Linux (PAUSED by the maintainer on 2026-12-02: no session holds it and no new Linux work is started until they say so; the code, its tests and the Linux CI jobs stay, and a change to shared code still gets its Linux arm; the state at the pause is in the lane's hand-over note) | none (`garim-c5` held it until the pause and now holds the macOS lane) | `platform/linux`; `crates/garim-capture/src/linux`; `garim-vcam`'s Linux side; `crates/garim-app/src/linux_env.rs` and the Linux part of `garim-app`'s `platform` module | The Linux guest (Ubuntu 26.04) and the Debian 13 guest (kernel 6.12, the packaged v4l2loopback 0.15.0; since 2026-12-02) |
| UI | `garim-be` | `crates/garim-app` (except the Linux lane's files and the coordinator's `source` files), `i18n/`, `design/`, `assets/` | The Mac (no guest) |

## Queues (2026-12-02, evening)

**Windows.** (1) The camera switch in `scripts/run_spike_s3_windows.ps1`
(its `system-rate` mode), then its `case` mode brought in step with the
example's arguments; the script belongs to the Windows lane for both.
(2) B2: the filter and the host side, after ADR-0021 is accepted; the
layout and codec with their tests and fuzz target may start before.
(3) Capture part 2 on a real camera: the rows that need no hand, once a
camera is passed to the guest.

**Linux.** (1) The system theme read through the portal (ADR-0010,
amendment). (2) The Linux runner of `spike_s3`: rewritten for the
capture trait, with the crash-report guard change of pull request
#102; `scripts/run_spike_s3_linux.sh` belongs to the Linux lane for
it. (3) B3: the backend, after ADR-0022 is accepted. (4) Capture part 2
on a real camera, as for Windows.

**UI.** A4-5: the main view's drawing, then the shell that opens the
window; then the tray (pulled forward), the two controls, A4-6, A4-7,
A4-9.

**macOS** (2026-12-02, evening). C4d (a reopen request that can be lost),
C4e, C3c (a lost permission prompt), the camera choice, K1c-3 (plan only
until the maintainer is at the Mac), B1a.

**UI** (2026-12-02, late). K1c-2, the app's half of "a reader starts
Garim": K1c-2a merged (the argument accepted); K1c-2b (a host with no
window, with the idle quit) after K1c-1 merges; the host that may not
feed leaving before the instance check (ADR-0021, "Who may feed"), on a
`pub` asked of the Windows lane; K2c (the "no camera" row); T3b (the
Windows tray), step 1; K2b2a waits on a hands-on row.

**Windows** (2026-12-02, late). The `pub` for the UI lane's check; #229
(a stop from inside `Receive` racing a run); the measurements the UI
lane's tray and windowless host will ask for.

**Coordinator.** Phase 2: the scenarios through the whole loop; the
real loop source (the capture clock and default device, a transport
with no driver under ADR-0023, the source itself). macOS: the sink
ownership rule waits for measurements on the installed extension. The
checklists for the hands-on sessions are kept with the coordinator's
notes and are copied into the roadmap when a session is planned.

## Notes that are not in the repository

Plans, designs, precedent research and the maintainer's decisions of
earlier sessions are kept on the development Mac in `~/.garim-notes/`
(one file per plan or design; in each, later sections override earlier
ones). They are working notes, not sources: code comments, ADRs and
pull requests cite the primary source, never these files.
`~/.garim-notes/winguest/run.sh` and `linuxguest/run.sh` run a command
in a guest from a worktree; a session never reads `~/.garim-vm`.
The ONNX Runtime library for tests is `~/.garim-notes/ort/osx-arm64/
libonnxruntime.dylib` (`GARIM_ONNXRUNTIME_TEST_LIBRARY`, with
`ORT_DISABLE_TELEMETRY=1` and `ORT_RUNNING_UNIT_TESTS=1`).

A pull request that changes `garim-vcam`'s dependencies regenerates
`fuzz/Cargo.lock` too: `fuzz/` is its own workspace and CI builds it with
`--locked`.
