# Lanes

Who works on what while development runs as several sessions
(`.claude/rules/orchestration.md`, "Lanes"). The coordinator keeps this
file current.

| Lane | Session | Owns | Test machine |
| --- | --- | --- | --- |
| Coordinator, macOS | `garim-d6` | Shared files (see the rule); `platform/macos`; `crates/garim-capture/src/macos`; phase 2's loop on macOS; hands-on sessions with the maintainer | The Mac |
| Windows | `garim-50` | `platform/windows`; `crates/garim-capture/src/windows`; `garim-vcam`'s Windows side | The Windows guest |
| Linux | `garim-c5` | `platform/linux`; `crates/garim-capture/src/linux`; `garim-vcam`'s Linux side; `crates/garim-app/src/linux_env.rs` and the Linux part of `garim-app`'s `platform` module | The Linux guest |
| UI | `garim-be` | `crates/garim-app` (except the Linux lane's files), `i18n/`, `design/`, `assets/` | The Mac (no guest) |

## Queues (2026-12-02)

**Windows.** (1) B2: the DirectShow filter, continuing from the spike's
part 1 (`docs/roadmap.md` section 9, "Lane B2's spike"; worktree branch
`feat/vcam-win-spike-part1`): the spike's part 2 and the transport ADR
come first. (2) Capture part 2 needs a real camera and the maintainer:
prepare its checklist only.

**Linux.** (1) A4-3b: apply the start-up decisions of `linux_env.rs`
(ADR-0010 and its amendment of 2026-12-02: `unix/:N`; the facts read
from libdbus, GLib, zbus and accesskit are in the amendment). (2) B3:
the `v4l2loopback` spike and its transport ADR. (3) Capture part 2
needs a real camera: checklist only.

**UI.** (1) A4-5: the window, tokens, fonts, top bar and the notice
strip, on top of A4-4 (liveness and the preview hand-off, in review
with the coordinator; its interface is fixed in the design note).
Quit must not wait for the loop; the window polls status and preview
while shown; the camera runs while the window is shown. (2) A4-6
settings, About and picker screens; (3) A4-7 first run and Help;
(4) A4-8 tray; (5) A4-9 not-running pictures.

**Coordinator.** A4-4 to its merge; the Linux Motion-JPEG pull
request; the roadmap; macOS B1 and the phase 2 loop.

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
