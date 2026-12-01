# Test fixtures and their sources

Every fixture in the repository is synthetic or comes from a source listed
here with its licence (`testing.md`, `privacy-invariants.md`). None holds a
frame, a pixel, a face or anything recorded from a camera.

## Fuzz seed corpus (`fuzz/seeds/`, ADR-0014)

Made-up headers and tables of the Windows transport (ADR-0021), written by
this repository's own generator test
(`cargo test -p garim-vcam --lib -- --ignored write_the_fuzz_seeds`, in
`crates/garim-vcam/src/windows/layout.rs`) and checked in. Licence:
GPL-3.0-or-later, as the repository.

| Path | What |
| --- | --- |
| `fuzz/seeds/windows_frames_header/*` | an 8-byte section length, then a frames header: valid; running with a frame published; each identity field changed; two fields changed at once; a changed field with a short section; cut to 0, 1 and 63 bytes; a section one byte short |
| `fuzz/seeds/windows_frames_header.verdicts` | the expected result of the header check for each of those seeds, asserted by `the_seed_verdicts_hold` |
| `fuzz/seeds/windows_readers_table/*` | a scan time, a last scan time, whether that scan came after a gap, and 32 remembered records, then a readers table: empty; full at first sight; zero tokens with heartbeats; moving heartbeats; still past the timeout; after a gap; a second gap in a row; a clock that went back; a wrong magic; a table one byte short |
