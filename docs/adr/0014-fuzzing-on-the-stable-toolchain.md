---
status: "proposed"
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
  per parser, a seed corpus in the repository. The targets call the
  parsers through the crates' public API; no `cfg(fuzzing)` in product
  code unless a target cannot be written otherwise.
- **Toolchain.** The repository's stable toolchain, with
  `cargo fuzz run --sanitizer none`. Every flag `cargo-fuzz` then passes
  is a stable `-C` or `--cfg` option (`rust-fuzz/cargo-fuzz@bf2fc66`
  `src/project.rs` L177-297); it was run on stable 1.100.1 on macOS arm64
  and found a planted crash. No rule changes: the roadmap's note that
  this ADR would bring nightly into `CLAUDE.md` and `rust.md` is dropped.
- **Where and how long.** One CI job on the Linux x64 runner, every pull
  request, each target for 30 s (`-max_total_time=30`), failing on a
  crash; the crashing input is uploaded as an artifact and then added to
  the corpus with its fix. rustls runs 10 s per target. Windows is left
  out: the `cargo-fuzz` README says it does not work there. The parsers
  are portable Rust, so one system finds their bugs.
- **What this does not find.** Memory errors that do not crash. Garim's
  parsers are safe Rust (`unsafe` is allowed only in FFI and driver
  glue), so a panic, an overflow in a debug build, a hang and memory
  exhaustion are what a fuzzer can find there, and all are found without
  a sanitizer. If a parser ever needs `unsafe`, option B is taken up by
  amending this ADR.
- **Dependencies.** `libfuzzer-sys` and `arbitrary`, in `fuzz/` only.
  `libfuzzer-sys` is `(MIT OR Apache-2.0) AND NCSA`; NCSA is not on the
  product's allow list. `fuzz/` gets its own `deny.toml` that adds NCSA
  and is checked by `cargo deny --manifest-path fuzz/Cargo.toml`; the
  product's `deny.toml` is not changed. Nothing in `fuzz/` is shipped.
- **Risk.** Stable use is not documented upstream (cargo-fuzz PR 440 is
  open). If a release of `cargo-fuzz` stops working on stable, the job
  fails, and the choice between pinning its version and option B comes
  back to the maintainer.

### Consequences

- Good, because the product and its rules stay on stable, with one small
  job and no second toolchain.
- Bad, because there is no AddressSanitizer, fuzzing runs on one system,
  and it rests on behaviour upstream does not promise.
- License consequence: NCSA (a permissive licence, FSF-listed as
  GPL-compatible) is allowed for the fuzz crate only; nothing is bundled.

### Confirmation

A5's first change adds `fuzz/` with one target and a planted bug the job
must find (then removed); the CI job; `cargo deny` over `fuzz/`.
`cargo-fuzz` is installed in CI at a pinned version.

## Pros and Cons of the Options

- **B.** tokio pins a dated nightly for its fuzz build. Good: sanitizer.
  Bad: a second toolchain and a rule change, for safe-Rust parsers.
- **C.** rustls does this. Bad: the Rust documentation "strongly
  discourages" `RUSTC_BOOTSTRAP`.
- **D.** image-png runs 120 s of OSS-Fuzz per pull request. Bad: Docker
  on Linux only, most CI minutes, a toolchain Garim does not choose.
- **E.** Good: corpus replay as ordinary tests on every runner. Bad: its
  guided runs use libFuzzer too, so it adds a dependency without removing
  the question.
- **F.** Bad: not coverage-guided; `engineering.md` asks for fuzz targets.

## More Information

Sources with commits and lines:
`research_notes/가림 캠 필터 공개코드 조사/fuzzing_on_stable.md`.
Relates to ADR-0007 (dependencies) and the transport ADRs, whose codecs
get the first targets.
