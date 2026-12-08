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

## The update check's signed fixtures (`tests/fixtures/updater/`, ADR-0026)

Made on 2026-12-08 for the reader's tests in
`crates/garim-app/src/updater/tests/` (which hold the same bytes as
constants, so a CRLF checkout cannot change what was signed) and the
`update_manifest` fuzz seeds. Licence: GPL-3.0-or-later, as the repository.
They hold no user data.

The tool: minisign 2.0.0's macOS build, downloaded from
`https://github.com/jedisct1/minisign/releases/download/2.0.0/minisign-2.0.0-macos.zip`
(159958 bytes, SHA-256
`011dbff0f96b630907b0e2b21f82219eeeff535c0798073384f61e1541922c86`, the
hash ADR-0026 pins), unzipped into a scratch directory and run from there.
The commands, in that directory:

```sh
minisign -G -E -W -p test.pub -s test.key
minisign -G -E -W -p other.pub -s other.key
printf 'format = 1\nversion = "0.1.1"\nreleased = "2026-12-08"\nmin_reader = "0.1.0"\n' > manifest.toml
minisign -S -s test.key -x good.minisig -t "garim updater test fixture" -m manifest.toml
minisign -S -s other.key -x other.minisig -t "garim updater test fixture" -m manifest.toml
minisign -S -l -s test.key -x legacy.minisig -t "garim updater test fixture" -m manifest.toml
cat good.minisig manifest.toml > garim-update.txt
cat other.minisig manifest.toml > garim-update-other-key.txt
cat legacy.minisig manifest.toml > garim-update-legacy.txt
rm test.key other.key
```

The two secret keys were deleted after signing and never committed. The
second key's public half is written into the test that accepts either of
two keys.

| Path | What |
| --- | --- |
| `tests/fixtures/updater/garim-update.txt` | the manifest signed with the test key (prehashed Ed25519, minisign's default) |
| `tests/fixtures/updater/garim-update-other-key.txt` | the same manifest signed with the second key |
| `tests/fixtures/updater/garim-update-legacy.txt` | the same manifest signed with the test key in the legacy format (`-l`) |
| `tests/fixtures/updater/test.pub` | the test public key |
| `fuzz/seeds/update_manifest/{signed,other-key,legacy}` | copies of the three signed files above |
| `fuzz/seeds/update_manifest/manifest-only`, `cut-after-signature`, `cut-in-signature`, `cut-in-manifest`, `empty` | `garim-update.txt` without its signature, cut after the fourth line, inside the signature's second line, inside the manifest's second line, and nothing |

## A real redirect chain (`crates/garim-app/src/updater/tests/redirect.rs`, ADR-0026)

`REAL_CHAIN` holds the two `Location` values GitHub sent on 2026-12-08 at
06:19:56 UTC for
`curl -sIL https://github.com/jedisct1/minisign/releases/latest/download/minisign-2.0.0-macos.zip.minisig`,
a public asset of another public project (Garim has no release yet): the
redirect to the tagged release, then to GitHub's signed, time-limited
asset URL on `release-assets.githubusercontent.com`. They name that public
asset and hold no user data. Copied as sent.
