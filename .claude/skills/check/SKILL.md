---
name: check
description: Definition-of-done check before handing off a change. Runs rustfmt, clippy -D warnings, the narrowest relevant tests then the affected crates' tests, cargo deny for license/ban changes, and the self-review checklist. Use before saying a change is complete, or when asked "is this done?".
argument-hint: "[crate] [test-filter]"
allowed-tools: Read, Glob, Grep, Bash(cargo fmt *), Bash(cargo clippy *), Bash(cargo lint *), Bash(cargo nextest *), Bash(cargo test *), Bash(cargo deny *), Bash(git diff *), Bash(git status *)
---

# Definition of done

Changed files:
!`git status --porcelain`

Run in this order and stop at the first failure (report it, fix it, rerun):

1. `cargo fmt --all --check`
2. `cargo lint` (clippy, all targets, `-D warnings`)
3. Narrowest tests for the change: `cargo nextest run -p $0 -E '$1'` when
   arguments are given; otherwise the tests of every crate with a changed
   file (`git diff --name-only` -> crate dirs).
4. If `Cargo.toml`/`Cargo.lock`/`deny.toml` changed: `cargo deny check licenses bans sources`.
5. If anything under `models/` changed: tell the user to run `/license-check`.

Then answer the self-review checklist from `.claude/rules/engineering.md`
in one line each, citing file:line for anything non-trivial:

1. Every new error path goes to `Neutral` or `Holding`, never to the raw frame.
2. The diff contains only the requested change.
3. Tests are the narrowest proof and fail without the change.
4. New `pub`/dependency/model/IPC -> ADR exists or is proposed.
5. No `unwrap`, frame `clone`, hot-path allocation, or `cfg(target_os)`
   outside `garim-vcam`.
6. Readable without this conversation.

Report: commands run with pass/fail, what could not be run and why (no
camera, wrong OS, no GPU), and the checklist answers. Do not claim "done"
if any step was skipped.
