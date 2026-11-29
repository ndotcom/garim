# Privacy invariants (always loaded)

These expand CLAUDE.md's invariants into checkable statements. Any change
that weakens one needs an ADR and explicit user approval.

## Fail closed
- The pipeline has one state machine (`garim-core`) with states
  `Covered`, `Degraded`, `Blackout`. There is no state in which the raw frame
  reaches the virtual camera.
- Detector miss, landmark `presence` below threshold, tracker lost-track
  buffer exhausted, inference timeout, or any `Err` on the hot path moves to
  `Degraded` (keep last pose, grow mask by a safety margin) and, after the
  configured grace period, to `Blackout` (full blur or blank). Never to raw.
- The segmentation mask and the face mask are combined so a disagreement
  between them still covers the face (union of covering regions).
- Startup, device switch and resolution change emit `Blackout` frames until
  the first `Covered` frame exists.
- Tests for every new vision/render feature include a "model returns
  nothing" case and a "model panics/times out" case.

## No recognition, no templates
- Forbidden: identity embeddings, face matching, face search, age/gender/
  emotion inference, per-person profiles, "remember this face".
- Landmarks live only in per-frame buffers; they are not serialized.

## No network, no persistence
- Only `garim-app`'s updater module may use sockets, HTTP clients or DNS,
  gated behind a user-visible opt-in. `clippy.toml` disallows the std net
  types elsewhere; do not widen that list.
- Never write frames, crops, masks or landmarks to disk, logs, crash dumps or
  test snapshots of real users. Test fixtures are synthetic or CC0/consented
  images listed in `tests/fixtures/SOURCES.md`.
- `tracing` only: no `println!`/`dbg!` in library crates; never log pixels.

## Review checklist (used by the privacy-reviewer subagent)
1. Can any path emit an uncovered frame? Name the state transition.
2. Does any new dependency open sockets or files outside the config dir?
3. Is any biometric-looking data computed, stored or sent?
4. Are new error paths handled by degrading, not by passing through?
