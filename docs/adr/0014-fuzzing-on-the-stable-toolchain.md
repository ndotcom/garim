---
status: "accepted"
date: 2026-11-30
decision-makers: [project owner]
consulted: [roadmap track A5, engineering.md, rust.md, ADR-0007]
informed: [contributors]
---

# Fuzz targets live in their own workspace and run on the stable toolchain

## Context and Problem Statement

`engineering.md` gives every parser of data from another process or the
network a `cargo fuzz` target (the drivers' frame header, the update
manifest, `MANIFEST.toml`). `CLAUDE.md` and `rust.md` say "stable
toolchain, no nightly features", and the roadmap assumed `cargo fuzz`
needs nightly and that this ADR would say how the fuzz crate gets it.
Track A5 starts with this ADR.

## Decision Drivers

- The product never depends on a nightly feature.
- A parser bug is found on a pull request, not after release.
- CI time and upkeep stay small; fuzz-only dependencies stay out of the
  product's licence and advisory checks.

## Considered Options

A. `fuzz/` as its own workspace, stable toolchain, no sanitizer.
B. A, plus a dated nightly inside `fuzz/` for AddressSanitizer.
C. Stable with `RUSTC_BOOTSTRAP=1`.
D. ClusterFuzzLite or OSS-Fuzz on pull requests.
E. `bolero`.
F. `proptest` only.

## Decision Outcome

Chosen option: A.

- **Layout.** A `fuzz/` directory with its own `Cargo.toml`, `[workspace]`
  table and `Cargo.lock`, excluded from the product workspace, one target
  per parser. The seed corpus holds made-up headers and manifests only,
  never a frame or a pixel payload (invariant 4), and is listed in
  `tests/fixtures/SOURCES.md`.
- **Toolchain.** The repository's stable toolchain, with
  `cargo fuzz run --sanitizer none`. Every flag `cargo-fuzz` then passes
  is a stable `-C` or `--cfg` option, debug assertions included
  (`rust-fuzz/cargo-fuzz@bf2fc66` `src/project.rs` L177-297). It was run
  that way on stable 1.100.1 on macOS arm64, built from that commit, and
  found a planted crash; Linux x64 with a released version is first shown
  by the Confirmation below. No rule changes: the roadmap's line "Still
  to come: nightly features for the fuzz crate only" is removed with this
  ADR's approval.
- **Where and how long.** One CI job on the Linux x64 runner on every pull
  request, each target for 10 s (`-max_total_time=10`, as rustls does),
  with `-timeout=5` and a memory limit so a hanging input fails the job
  instead of holding it (libFuzzer's default is 1200 s). A crash fails the
  job; its input is uploaded and joins the corpus with the fix. Windows
  is left out: the `cargo-fuzz` README says it does not work there and
  the rust-fuzz book says it does (cargo-fuzz issue 450).
- **`unsafe`.** Without a sanitizer a fuzzer finds panics, overflow,
  hangs and memory exhaustion, not memory errors that do not crash. So
  the codecs fuzzed under this ADR (the transports' frame headers, the
  update manifest, `MANIFEST.toml`) are written without `unsafe`; the
  `unsafe` that `rust.md` allows in `garim-vcam` stays in the glue that
  maps memory, outside the decoding. A parser that cannot be written so
  brings option B back by amending this ADR.
- **First target** (amended 2026-11-30 by the maintainer; it was "the macOS
  transport's codec from A5", which has no frame header). The first codec
  that reads another process's bytes among B2's Windows ring header and
  B3's Linux transport, whichever lands first; the job is added with it,
  not before. A5.2's macOS reader-count decoder joins once `fuzz/` exists.
- **Dependencies, and what the maintainer is asked.** `libfuzzer-sys`
  and `arbitrary`, in `fuzz/` only, never shipped. `libfuzzer-sys` is
  `(MIT OR Apache-2.0) AND NCSA`, and NCSA is not on the allow list.
  Accepting this ADR approves one change to `deny.toml`: an exception
  that allows NCSA for `libfuzzer-sys` alone (one entry in the
  existing `exceptions` list of `[licenses]`),
  and `cargo deny` then also checks `fuzz/Cargo.toml`. No second deny
  file. `cargo-fuzz` (MIT OR Apache-2.0) is a tool installed in CI at a
  pinned version, as the other tools in `ci.yml` are.
- **Risk.** Stable use is not documented upstream (cargo-fuzz PR 440 is
  open). If a release stops working on stable the job fails, and the
  choice between pinning and option B comes back to the maintainer.

### Consequences

- Good, because the product and its rules stay on stable, with one small
  job and no second toolchain.
- Bad, because there is no AddressSanitizer, fuzzing runs on one system,
  and it rests on behaviour upstream does not promise.
- License consequence: NCSA is allowed for one fuzz-only crate. The FSF
  lists it as "a lax, permissive non-copyleft free software license,
  compatible with the GNU GPL" (gnu.org/licenses/license-list.html#NCSA).

### Confirmation

The change that adds the first codec (B2's or B3's, amended 2026-11-30;
it was A5's) also adds `fuzz/` with its target, a
planted bug the job must find on Linux x64 (then removed), the CI job and
`cargo deny` over `fuzz/`.

## Pros and Cons of the Options

- **B.** tokio pins a dated nightly for its fuzz build. Good: sanitizer.
  Bad: a second toolchain and a rule change, for safe-Rust parsers.
- **C.** rustls does this. Bad: the Rust documentation "strongly
  discourages" `RUSTC_BOOTSTRAP`.
- **D.** image-png runs 120 s of OSS-Fuzz per pull request. Bad: Docker
  on Linux only, most CI minutes, a toolchain Garim does not choose.
- **E.** Good: corpus replay as ordinary tests on every runner. Bad: one
  more dependency and a second way to run the same engine.
- **F.** Bad: not coverage-guided; `engineering.md` asks for fuzz targets.

## More Information

Sources with commits and lines:
`research_notes/가림 캠 필터 공개코드 조사/fuzzing_on_stable.md`.
Relates to ADR-0007 (dependencies) and the transport ADRs, whose codecs
get the first targets.
