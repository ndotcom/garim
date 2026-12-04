---
name: bench
description: Run and compare criterion benchmarks for the frame pipeline. Use when touching garim-core, garim-vision or garim-render hot paths, or when asked whether a change is faster.
argument-hint: "[crate] [bench-filter]"
allowed-tools: Read, Glob, Grep, Bash(cargo bench *), Bash(git stash *), Bash(git switch *), Bash(ls *)
---

# Benchmark a hot-path change

Target: 720p30; the reference machine on macOS is an Apple M1 (maintainer,
2026-12-04), on Windows and Linux a 2018-class laptop CPU; every stage must stay under its
budget in `crates/garim-core/benches/BUDGETS.md`.

1. Baseline first. If the working tree is dirty, `git stash push -m bench`,
   run `cargo bench -p $0 -- $1 --save-baseline before`, then `git stash pop`.
   (Benchmarks compile in release mode and can take minutes; run them in the
   background and keep working.)
2. With the change: `cargo bench -p $0 -- $1 --baseline before`.
3. Report per benchmark: before, after, delta %, and criterion's verdict
   (improved / regressed / no change). Treat >3% regression on any stage as
   a blocker unless the user accepts it.
4. Never benchmark with real webcam input; use the synthetic fixtures under
   `crates/garim-vision/benches/fixtures/` so results are reproducible.
5. If no benchmark covers the changed code, add one next to the nearest
   existing bench before claiming a speedup.
