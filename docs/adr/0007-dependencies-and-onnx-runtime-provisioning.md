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
| `garim-vision` | `ort = "=2.0.0-rc.15"` with `default-features = false`, `features = ["std", "load-dynamic", "tracing"]`; `tract-onnx` |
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
`load-dynamic` asks for API 17, so any runtime from 1.17 on is accepted.
The code loads the library only through `ort::init_from` with an absolute
path, which returns an error; the default path panics when the library is
missing and searches by bare file name. If loading fails, inference runs
on `tract`; the output is neutral until the first processed frame, and
stays neutral if `tract` fails too.

**Telemetry.** Microsoft's builds of ONNX Runtime have telemetry on by
default on Windows, and `ort`'s environment builder defaults to
`telemetry: true`. Invariant 3 says telemetry does not exist. Garim builds
its one environment, kept for the life of the process, with
`.with_telemetry(false)` in the only function that may call
`ort::init_from`; `clippy.toml` disallows `ort::init` and `ort::init_from`
elsewhere, and "ONNX Runtime telemetry is off" joins the
`privacy-reviewer` checklist. `ort` offers no way to read the setting
back, so the proof is an ETW trace: spike S2 records on the Windows guest
(ARM64 build) and on the x64 CI runner whether any event is emitted, also
before telemetry is switched off. If one is, Windows does not ship this
build and this ADR is revised.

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
- Bad, because gungraun needs Valgrind and runs only on Linux.
- Bad, because the bans on `ort/download-binaries`, `tls-native` and
  `fetch-models` are not enforced by a tool until a `[bans] features`
  entry is added to `deny.toml`, which task 0.4 proposes to the maintainer.
- License consequence: every crate in the table is MIT, Apache-2.0 or
  both. ONNX Runtime is MIT with `ThirdPartyNotices.txt`; the release
  bundle carries both, and the macOS library is re-signed at release.

### Confirmation

`cargo deny check` in CI; the script fails on a hash mismatch; tests
`onnx_runtime_missing_sends_neutral_until_first_tract_frame` and
`onnx_runtime_and_tract_failing_ends_in_neutral`; the ETW traces of S2;
`cargo lint` with the two disallowed methods; the gungraun job.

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
- Not verified: why the Microsoft repository is gone; whether ONNX
  Runtime emits an event before telemetry can be disabled (S2); the
  licence of egui's default fonts (avoided by not enabling them).
- Relates to ADR-0001, ADR-0006, ADR-0008, ADR-0009.
