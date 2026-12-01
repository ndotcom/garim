# Product invariants (always loaded)

These expand CLAUDE.md's invariants into checkable statements. Any change
that weakens one needs an ADR and explicit user approval.

## Cover policy (ADR-0004)
- One state machine (`garim-core`) with states `Covered`, `Holding`,
  `FaceNotFound`, `NoPerson`, `Neutral`.
- `Covered`: every detected face is covered.
- `Holding`: detector miss, landmark `presence` below threshold or tracker
  lost-track buffer running. Keep the cover at the predicted pose and grow
  it by a safety margin for the grace period.
- `FaceNotFound`: a person is still segmented after the grace period. The
  output follows the user's setting: strong blur of the whole frame
  (default), a whole-frame cover (a solid frame, or an image the user chose,
  with no pixel of the camera picture), or show as is.
  "Show as is" is the only setting under which a bare face is sent, and the
  status line says so while it happens.
- `NoPerson`: nobody in the picture; the scene passes through with the
  background effect.
- `Neutral`: start-up, device switch, resolution change, wake from sleep,
  inference timeout or any `Err` on the hot path send a neutral frame until
  the next processed frame. An error never falls through to the raw frame.
  A process that dies (an abort inside a capture backend, ADR-0008) is an
  allowed outcome only because the driver then shows its "Garim is not
  running" frame and core dumps and error reports are switched off at
  start-up, so no frame reaches disk.
  One more stated exception, on Linux only, accepted by the maintainer on
  2026-12-02 (ADR-0022, "What the maintainer decided", item 7): the
  v4l2loopback module allocates its frame buffers uncleared, so for a few
  milliseconds when Garim takes the device a reader that starts streaming
  at that instant can be handed memory Garim did not write, which on a
  machine that captures can be a raw camera frame. Garim primes every
  buffer at each take and its helper keeps the device open; the exception
  ends when the module clears its buffers or Garim writes through mapped
  buffers. It excuses nothing else: no path of Garim's own code may send
  the raw frame.
- Every detected face is covered; there is no "only my face" mode, because
  telling faces apart would be recognition.
- Tests for every new vision/render feature include a "model returns
  nothing" case (expects the cover policy above) and a "model errors or
  times out" case (expects the neutral frame).
- Wording: Garim "covers" faces. Never claim anonymity or identity
  protection in UI, docs or release notes.

## No recognition, no templates
- Forbidden: identity embeddings, face matching, face search, age/gender/
  emotion inference, per-person profiles, "remember this face".
- Landmarks live only in per-frame buffers; they are not serialized. The
  one state kept across frames is the artwork filter's of ADR-0015: per
  track, the smoothed centre, size and eye-line vector, in a table of
  bounded size that is cleared on a new capture generation, freed when
  the track leaves, and never logged or written (maintainer,
  2026-12-01).

## No network, no persistence
- Only `garim-app`'s updater module may use IP networking (TCP, UDP, DNS,
  HTTP clients), gated behind a user-visible opt-in. Local IPC is allowed
  only in the forms ADR-0010 names, each with what it may carry; a display
  or bus that is not a local Unix socket is not used. `clippy.toml` disallows the std net
  types elsewhere; do not widen that list.
- ONNX Runtime's own telemetry is off: the one function that may
  initialise it (the CI control `scripts/ort_create_env.py` aside,
  ADR-0007) loads the library only when `ORT_DISABLE_TELEMETRY` and
  `ORT_RUNNING_UNIT_TESTS` are both `1`, and builds its one environment with
  the API switch off too. CI proves on every platform that nothing is
  emitted or written (ADR-0007).
- Never write frames, crops, masks or landmarks to disk, logs, crash dumps or
  test snapshots of real users. Test fixtures are synthetic or CC0/consented
  images listed in `tests/fixtures/SOURCES.md`.
- `tracing` only: no `println!`/`dbg!` in library crates; never log pixels.

## Review checklist (used by the privacy-reviewer subagent)
1. Can any path send the raw frame outside the two allowed cases (`NoPerson`;
   `FaceNotFound` with the setting "show as is")? Name the state transition.
2. Does any new dependency open an IP socket, use local IPC outside the
   forms ADR-0010 names, or open files outside the config dir? (The host
   reading the ONNX Runtime library and the model from its own
   installation, at the places ADR-0019 fixes, is allowed; so is opening
   camera and virtual-camera device nodes and reading the system's
   attributes about them, such as `/dev/video*`, `/sys/class/video4linux`
   and `/sys/module/v4l2loopback` on Linux, which is what capture and the
   virtual camera are; maintainer, 2026-12-02.)
3. Is any biometric-looking data computed, stored or sent?
4. Do new error paths go to `Neutral` or `Holding`, never to pass-through?
5. Is ONNX Runtime still initialised in one place, behind the two
   environment switches and with `with_telemetry(false)`, and do the CI
   telemetry checks still run with their control?
