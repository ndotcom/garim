---
paths:
  - "**/tests/**"
  - "**/benches/**"
  - "**/*_test.rs"
  - "**/fixtures/**"
---

# Writing tests and benchmarks

- Name tests by behaviour: `lost_track_keeps_cover_for_grace_period`, not
  `test_tracker_2`. One assertion theme per test.
- Build inputs with small helpers (`fixtures::frame_720p()`,
  `fixtures::face_box_centered()`); no 50-line setup blocks copied between
  tests.
- Every vision/render feature has, at minimum:
  `<feature>_follows_cover_policy_when_model_returns_nothing` and
  `<feature>_sends_neutral_frame_when_model_errors_or_times_out` (the
  background effect:
  `<feature>_draws_no_matte_output_when_model_errors_or_times_out` in
  place of the second, ADR-0028).
- Time is injected: it comes in as a parameter, on the frame's stamp, and
  a test advances it explicitly by building later stamps. There is no
  clock type (`engineering.md`, ADR-0017). A test that sleeps is rejected.
- Golden images: `insta` snapshots with a per-test tolerance comment
  explaining why that tolerance (e.g. "guided-filter edge jitter <= 2 px").
  Regenerate snapshots only after viewing the diff; say so in the commit.
- Fixtures are synthetic (rendered heads, CC0 images with a line in
  `tests/fixtures/SOURCES.md`). Never add a photo of a real person,
  including yourself.
- Property tests (`proptest`): state the invariant in the test name and keep
  strategies small enough to run in < 1 s.
- Benchmarks: one `criterion` group per stage; inputs from the same
  synthetic fixtures; compare with `/bench` and record the budget in
  `crates/garim-core/benches/BUDGETS.md`.
- Run the narrowest thing first (`cargo nextest run -p <crate> -E 'test(name)'`),
  then the crate, then the workspace only when touching shared code.
