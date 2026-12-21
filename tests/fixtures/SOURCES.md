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
| `fuzz/seeds/own_cover/{baseline,progressive,cmyk}.jpg` | copies of the own-picture reader's JPEG fixtures (`crates/garim-app/tests/fixtures/own_cover/`, below), the same bytes and hashes |
| `fuzz/seeds/own_cover/fuzz-idct-stride.jpg` | a copy of `crates/garim-app/tests/fixtures/own_cover/fuzz-idct-stride.jpg` (below), the same bytes and hash |
| `fuzz/seeds/own_cover/{rgba,grey,palette-trns,wide-header}.png` | tiny PNGs for the same reader (ADR-0030), written on 2026-12-15 with Python 3.15.0's standard library (`zlib`, `struct`) by the script below: 2x2 RGBA, 2x2 grey, 2x2 palette with `tRNS`, and a 4097x1 RGBA header with no image data |
| `fuzz/seeds/windows_readers_table/*` | a scan time, a last scan time, whether that scan came after a gap, and 32 remembered records, then a readers table: empty; full at first sight; zero tokens with heartbeats; moving heartbeats; still past the timeout; after a gap; a second gap in a row; a clock that went back; a wrong magic; a table one byte short |

The own-picture PNG seeds, run as `python3 -I script.py fuzz/seeds/own_cover`:

```python
import struct, sys, zlib

def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

def png(width, height, colour, rows, extra=b""):
    ihdr = struct.pack(">IIBBBBB", width, height, 8, colour, 0, 0, 0)
    idat = zlib.compress(b"".join(b"\0" + row for row in rows)) if rows else None
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + extra
            + (chunk(b"IDAT", idat) if idat else b"") + chunk(b"IEND", b""))

out = sys.argv[1]
seeds = {
    "rgba.png": png(2, 2, 6, [bytes([200, 30, 30, 255, 30, 180, 60, 128])] * 2),
    "grey.png": png(2, 2, 0, [bytes([10, 240])] * 2),
    "palette-trns.png": png(2, 2, 3, [bytes([0, 1])] * 2,
                            chunk(b"PLTE", bytes([200, 100, 50, 5, 6, 7])) + chunk(b"tRNS", bytes([100]))),
    "wide-header.png": png(4097, 1, 6, []),
}
for name, data in seeds.items():
    open(f"{out}/{name}", "wb").write(data)
```

| Seed | Bytes | SHA-256 |
| --- | --- | --- |
| `fuzz/seeds/own_cover/rgba.png` | 77 | `4adf1f055682eb334db898429ad77b17d25f7edcb4ed436164020d91c11ec5fc` |
| `fuzz/seeds/own_cover/grey.png` | 71 | `09281af9ef8dd6456d13254b46ebcc512f770a4b600a4c44628410d4ef1982b1` |
| `fuzz/seeds/own_cover/palette-trns.png` | 102 | `a4bd47a80356b88b4e5ab9ee3734abc388cdc5ddba11860e4913bd5072512db4` |
| `fuzz/seeds/own_cover/wide-header.png` | 45 | `bdfa8173ddff1bed9ee2d03afc679764d9418625b54d20041350839771b8bc5a` |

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
| `fuzz/seeds/update_manifest/macos-table-good`, `macos-table-too-large`, `macos-table-malformed` | `manifest-only` plus a `[platforms.macos-arm64]` table: a valid one; a `size` one above `MAX_PAYLOAD`; a `sha256` that is not 64 hexadecimal digits. Own text, unsigned; pinned by the test `the_fuzz_seeds_with_a_macos_table_are_newer_with_their_file` |
| `tests/fixtures/updater/garim-update-two-tables-unsigned.txt` | UNSIGNED text, not signed with the test key or any key: the output of `scripts/update-manifest.sh` with a macOS table and a `windows-x64` table, made on 2026-12-21 by `bash scripts/update-manifest.sh 0.1.1 2026-12-08 0.1.0 Garim-0.1.1-macos-arm64.zip 12345678 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef windows-x64 Garim-0.1.1-windows-x64-setup.exe 23456789 fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210`; made-up names, sizes and hashes; compared byte for byte by `scripts/test_update_manifest.sh`; pinned by the tests `the_two_table_seed_is_the_fixture_and_the_reader_takes_it` and `the_two_table_fixture_gives_each_target_its_file` |
| `tests/fixtures/updater/setup-names.txt` | own text: one Windows Setup name and the word `accept` or `refuse` per line, LF, as garim-app's `is_setup_name` decides it; `scripts/test_update_manifest.sh` asserts the script gives the same verdict on each line; pinned by the test `setup_names_agree_with_the_signing_script` |
| `fuzz/seeds/update_manifest/two-tables-good` | a copy of `garim-update-two-tables-unsigned.txt`; own text, unsigned; pinned by the tests `the_two_table_seed_is_the_fixture_and_the_reader_takes_it` and `the_two_table_fixture_gives_each_target_its_file` |

## A real redirect chain (`crates/garim-app/src/updater/tests/redirect.rs`, ADR-0026)

`REAL_CHAIN` holds the two `Location` values GitHub sent on 2026-12-08 at
06:19:56 UTC for
`curl -sIL https://github.com/jedisct1/minisign/releases/latest/download/minisign-2.0.0-macos.zip.minisig`,
a public asset of another public project (Garim has no release yet): the
redirect to the tagged release, then to GitHub's signed, time-limited
asset URL on `release-assets.githubusercontent.com`. They name that public
asset and hold no user data. Copied as sent.

## The own-picture reader's JPEGs (`crates/garim-app/tests/fixtures/own_cover/`, ADR-0030)

Three 32x20 JPEGs of three flat colour blocks (x below 8: red 200,30,30;
x 8 to 23: green 30,180,60; the rest: blue 40,60,200), for the tests in
`crates/garim-app/src/own_cover/tests.rs`: synthetic, no picture of
anything. Licence: GPL-3.0-or-later, as the repository. Made on
2026-12-15 on macOS 26.6.2 with libjpeg-turbo 3.2.0's `cjpeg` and
`jpegtran` (Homebrew) and the system's `sips` (sips-316). The
source, `blocks.ppm` (not committed; SHA-256
`9d078f7a5a0ddca40ec852713d24e1ac05467781e90eca7e436ef7c9b59363c7`), was
written by the first command. The commands:

```sh
python3 -c 'open("blocks.ppm","wb").write(b"P6\n32 20\n255\n"+bytes(b for y in range(20) for x in range(32) for b in ((200,30,30) if x<8 else (30,180,60) if x<24 else (40,60,200))))'
cjpeg -quality 95 -baseline -outfile baseline.jpg blocks.ppm
cjpeg -quality 95 -progressive -outfile progressive.jpg blocks.ppm
sips -s format jpeg -m "/System/Library/ColorSync/Profiles/Generic CMYK Profile.icc" baseline.jpg --out cmyk-with-profile.jpg
jpegtran -copy none -outfile cmyk.jpg cmyk-with-profile.jpg
```

`jpegtran -copy none` drops the embedded colour profile (Apple's), so
`cmyk.jpg` holds four components, an Adobe marker and no profile.

| Path | What | SHA-256 |
| --- | --- | --- |
| `crates/garim-app/tests/fixtures/own_cover/baseline.jpg` | baseline, 743 bytes | `4c0ffbbdc0f43f57d1fb18b74eff1a15ea4968545a1e5af31bca473e97f03981` |
| `crates/garim-app/tests/fixtures/own_cover/progressive.jpg` | progressive, 585 bytes | `14c90c5ebcb1e205037dcf33cbeba92b7575be598929e0302685cb4d03ef9ada` |
| `crates/garim-app/tests/fixtures/own_cover/cmyk.jpg` | CMYK, 806 bytes | `95e60659c21726103c499998e509bed349d60a7d3a659e9ccf7c3545b54ddfb5` |
| `crates/garim-app/tests/fixtures/own_cover/fuzz-idct-stride.jpg` | 583 bytes; found by CI's fuzz run 49443856708 on 2026-12-15, a mutation of the synthetic `cmyk.jpg` (no picture of anything); it makes zune-jpeg 0.5.15 panic on x86-64 with AVX2 (`idct/avx2.rs:246`) and on aarch64 (`idct/scalar.rs:37`). Copied as found, never opened in a viewer | `21678b4d29efc8e5dbdef74f528060736971d173ec621bbcdb2177240ea730d3` |
