# A6 research: Motion-JPEG decoder and pixel conversion (2026-11-30)

Read-only research for the ADR that opens track A6. Nothing in the repository
was changed. Sources were fetched into the scratchpad:

- crates from crates.io (`<scratchpad>/src/<crate>-<ver>/`, plus the cargo
  registry cache for zune-jpeg 0.5.15, image 0.25.10, mozjpeg 0.10.13,
  mozjpeg-sys 2.2.3, nokhwa 0.10.11 and its bindings, v4l 0.14.0)
- crates.io API metadata (`<scratchpad>/meta/*.json`)
- projects at these commits (`<scratchpad>/fresh/`):
  Chromium `abd5304f7a5f6e2f1903f0d398eb50803e0c34f1` (its DEPS pins libyuv
  `1e2e3a35993609da1d89ac170b907719d555f4b3` and libjpeg_turbo
  `640f254ad0fa03f6b1f29f89b7dd9366f2f6e533`), OBS
  `6b658101861d406e6e5c0e2d3c99fa094a0bfde4`, libwebrtc
  (webrtc.googlesource.com, main at fetch time; file `webrtc_sha`), Firefox
  `7de980e71adb1c292815c0c307fe6d58903f5698`, libjpeg-turbo
  `5b2e0e9269f1fff760d867be97b7ba5f79188227`, v4l-utils (GitHub mirror
  gjasny/v4l-utils) `95ad25f6a77a0a6650f5f657ac2c5046efcd04a0`, RustSec
  advisory-db `05e4504a7e156a2c313ce29dd5b4c15cd76ce1dc`.
- One scratch measurement program (`<scratchpad>/bench-mjpeg/`), run on this
  Mac (Apple M1). It is not a 2018-class x86 laptop; only the NEON paths ran.

Tags used below: **[src]** read in the source at the version or commit named;
**[run]** observed in the scratch program; **[meta]** crates.io metadata;
**[doc]** vendor documentation; **[readme]** the project's own README or
issue text, not checked further.

---

## 1. Motion-JPEG decoders usable from Rust

### 1.1 zune-jpeg

- Latest stable 0.5.15, published 2026-03-26; newest pre-release
  0.5.16-rc3, 2026-10-19. Licence `MIT OR Apache-2.0 OR Zlib`. All three are
  on Garim's allow list. **[meta]**
- Pure Rust. Its only dependency is `zune-core` (Cargo.toml L59-60). It needs
  no C toolchain. **[src]**
- SIMD: the default features are `x86` and `neon` (Cargo.toml `[features]`).
  AVX2 is chosen at runtime (`zune-core` 0.5.3 `options/decoder.rs`
  L599-611, `is_x86_feature_detected!("avx2")`). NEON is used for the IDCT,
  the colour conversion and the upsampling (`src/idct/neon.rs`,
  `src/color_convert/neon64.rs`, `src/upsampler/neon.rs`;
  `color_convert.rs` L83-89, `idct.rs` L64-70). It has no SSE-only path for
  the IDCT, so a CPU without AVX2 runs the scalar code. **[src]**
- Output into a caller's buffer: `decode_into(&mut [u8])` (decoder.rs
  L827-846). **[src]** It still allocates on every frame. A new
  `JpegDecoder` has to be built for each frame, because `new` takes the input
  stream (decoder.rs L229). Each decode then allocates scratch memory:
  `components.rs` L191-196, `mcu.rs` L164 and L191. **[src]** Measured:
  17 allocations, 142,288 bytes, per 1280x720 4:2:2 frame. **[run]**
- YUV output: the output colourspace may be set to `YCbCr`. That gives
  interleaved, upsampled 4:4:4 YCbCr and skips the RGB conversion. It works
  in 0.5.15. **[run]** Planar, not upsampled output ("raw" planes) exists
  only in the pre-release 0.5.16-rc3, as `JpegDecoder::raw_output` and
  `RawDecodeSession::decode_into_planes` (rc3 `decoder.rs` L600-612, L1830).
  It was added by PR #440, merged 2026-10-06. **[src]**
- Missing Huffman tables. In 0.5.15 the standard tables are filled in only
  when the frame carries an APP0 `AVI1` marker (decoder.rs L580-585 sets
  `is_mjpeg`; misc.rs L290-296 calls `fill_default_mjpeg_tables`). **[src]**
  A frame with no DHT and no `AVI1` fails with "No DC table for component Y".
  **[run]** The UVC MJPEG payload specification quoted in issue #136 says
  that `AVI1` is optional unless the video is interlaced. **[readme]** The
  fix that drops the `AVI1` condition is PR #507, merged 2026-11-10 into
  `dev`. That is after rc3, so no published version has it. **[src: PR
  metadata, GitHub API]**
- Padding after the end-of-image marker: decoding stops at EOI (mcu.rs
  L625-636). A frame padded with zeros or with 0xFF bytes up to 1,843,200
  bytes decodes correctly. **[src] [run]**
- Speed on Apple M1, 1280x720 4:2:2, quality 85 synthetic frame, BGRA
  output: median 3.95 ms, p95 5.85 ms. **[run]** The README says it runs
  "within +- 10 ms" of libjpeg-turbo, measured on an 8K image. **[readme]**
- Correctness: it differs from libjpeg-turbo's BGRA output by at most 3 per
  channel on the test frame. **[run]** Issue #496 (open) reports that
  0.5.15 decodes some small, flat baseline JPEGs with wrong colours, fixed
  in 0.5.16-rc3. **[readme]**
- Fuzzing: the crate has `crates/zune-jpeg/fuzz` on `dev`. PR #457
  (2026-10-07) added CI fuzz targets for `decode_into` and raw output.
  OSS-Fuzz covers it indirectly: its `image-rs` project fuzzes the `jpeg`
  format, and image 0.25 decodes JPEG with zune-jpeg (oss-fuzz
  `projects/image-rs/build.sh` L31-41). zune-image has no OSS-Fuzz project
  of its own (HTTP 404). **[src]**
- RustSec: no advisory for zune-jpeg. **[src: advisory-db]**
- Activity: the repository was last pushed 2026-11-29. Issue #503 tracks
  gaps found while Chromium tried zune-jpeg as an experimental JPEG backend
  ("Rust JPEG experiment"). **[readme]**

### 1.2 jpeg-decoder

- Version 0.3.2, published 2025-06-21. Licence `MIT OR Apache-2.0`.
  **[meta]** Its README says it is "in maintenance mode as image-rs seeks to
  move over to the zune-jpeg crate" (README L1). **[src]**
- Pure Rust; its only optional dependency is `rayon`. **[src]**
- SIMD: SSSE3 on x86. NEON only behind the feature `nightly_aarch64_neon`
  (`src/arch/mod.rs` L7-51), which Garim's stable toolchain cannot use.
  **[src]**
- Output: `decode() -> Vec<u8>` only (decoder.rs L293); there is no
  caller-buffer API. `ColorTransform::None` returns the data without colour
  conversion (decoder.rs L79-81, L1345). **[src]** Measured: 3,269
  allocations, about 14 MB, per frame. **[run]**
- Missing Huffman tables: the same `AVI1` condition as zune-jpeg (decoder.rs
  L552, L817; parser.rs L629). A frame with no DHT and no `AVI1` fails.
  **[src] [run]**
- Padding after EOI: zero and 0xFF padding decode correctly. **[run]**
- Speed on M1 (scalar code, since NEON is nightly-only): median 7.51 ms.
  **[run]**
- Fuzzing: the repository has `fuzz/` and `fuzz-afl/`. RustSec: no advisory.
  **[src]**

### 1.3 turbojpeg (Rust bindings to libjpeg-turbo)

- `turbojpeg` 1.5.1, published 2026-07-25, and `turbojpeg-sys` 1.2.0,
  published 2026-05-27. Both are declared `Unlicense OR MIT`. **[meta]**
- Licence of the C code: `turbojpeg-sys` bundles libjpeg-turbo 3.1.0
  (`libjpeg-turbo/CMakeLists.txt` L8). That code is covered by the IJG
  licence and BSD-3-Clause, with Zlib for the SIMD code. For the TurboJPEG
  API, both IJG and BSD-3-Clause apply (libjpeg-turbo `LICENSE.md` L4-23,
  L37-38). **[src]**
  - IJG is not on Garim's allow list. Because the crate declares only
    `Unlicense OR MIT`, `cargo deny` would pass while the shipped binary
    carries IJG terms.
  - The FSF lists the IJG licence as "compatible with the GNU GPL"
    (<https://www.gnu.org/licenses/license-list.html#ijg>). **[doc]**
  - Using it means changing the allow list, which needs the maintainer's
    approval. The same applies to mozjpeg and to libyuv built with JPEG
    support.
- Build: it needs a C toolchain and CMake (the `cmake` build-dependency;
  `build.rs` L147-180), or a system library found through pkg-config. On x86
  it also needs NASM: without NASM it prints a warning and builds without
  SIMD (`build.rs` L203-205), and with the default feature `require-simd`
  the CMake build is asked to fail instead (L164). **[src]** On this Mac a
  vendored static build took 32 s and needed only CMake and cc. **[run]**
- SIMD: libjpeg-turbo's own code, NEON and x86 SIMD. **[src: `simd/` tree]**
- Output into a caller's buffer: `Decompressor::decompress(&[u8],
  Image<&mut [u8]>)`. Planar YUV without RGB conversion:
  `decompress_to_yuv(&[u8], YuvImage<&mut [u8]>)`
  (`src/decompress.rs` L337, L400). **[src]**
- Allocation: the Rust side allocates nothing per frame. **[run]** The C
  side does: it obtains its per-image memory with `malloc`
  (`jmemnobs.c` L30-34) and frees it after each image (`jcomapi.c`
  `jpeg_abort`). A counting Rust allocator does not see these calls.
  **[src]**
- Missing Huffman tables: always handled. `jinit_huff_decoder` fills in the
  standard tables because "Motion JPEG frames typically do not include the
  Huffman tables" (`jdhuff.c` L819-823). **[src]** A frame with no DHT and
  no `AVI1` decodes. **[run]**
- Padding after EOI: zero and 0xFF padding decode correctly. **[run]**
- Speed on M1: median 2.39 ms to BGRA, 2.00 ms to 4:2:2 planes. **[run]**
- Fuzzing: libjpeg-turbo is in OSS-Fuzz (`projects/libjpeg-turbo`). RustSec
  has no advisory for either crate; C-level CVEs were not searched.
  **[src]**

### 1.4 mozjpeg (nokhwa's default decoder)

- `mozjpeg` 0.10.13 (2025-02-18) is declared `IJG`. `mozjpeg-sys` 2.2.3
  (2025-01-21) is declared `IJG AND Zlib AND BSD-3-Clause`. **[meta]**
- It builds C code, with NASM for SIMD by default (features `nasm_simd`,
  `dep:nasm-rs`). **[src]**
- It handles missing Huffman tables the same way as libjpeg-turbo
  (`vendor/jdhuff.c` L817-821). **[src]**
- Planar output: `read_raw_data(&mut [&mut Vec<JSAMPLE>])` (decompress.rs
  L480). It needs `Vec`s, so it is not a plain caller slice. **[src]**
- nokhwa uses it in `mjpeg_to_rgb` and `buf_mjpeg_to_rgb`
  (nokhwa-core 0.1.9 `types.rs` L1456, L1521). **[src]**
- RUSTSEC-2020-0165 (unsound `read_scanlines`) is patched in 0.8.19 and
  later. **[src]**
- Compared with turbojpeg it gives Garim nothing extra, and its licence is
  declared plainly as IJG.

### 1.5 The `image` crate

- Version 0.25.10, published 2026-03-10, `MIT OR Apache-2.0`. **[meta]** Its
  `jpeg` feature is zune-jpeg (Cargo.toml L105-107, L231). **[src]**
- On top of zune-jpeg it costs more. `JpegDecoder::new` copies the whole
  input into a new `Vec` every time (`codecs/jpeg/decoder.rs` L30-33). It
  then hands the work to zune-jpeg's `decode_into` (L148-164). **[src]**
- It has zune-jpeg's behaviour on missing Huffman tables and its 0.5.15
  regression (issue #496). There is no reason to choose it over zune-jpeg
  directly.

### 1.6 Others searched

- `zune-image` 0.5.0 is the image framework built on zune-jpeg; it is not a
  separate decoder. **[meta]**
- `jpeg-encoder` is an encoder, licensed `(MIT OR Apache-2.0) AND IJG`; it
  was used only to make test frames. **[meta]**
- No other maintained pure-Rust baseline JPEG decoder was found. Searches:
  the crates.io API by name for the crates above, and the crates nokhwa and
  image depend on.

---

## 2. Letting the system decode

### Windows, Media Foundation

- A Source Reader decodes when the application asks for an uncompressed
  output type with `SetCurrentMediaType`: "The Source Reader will
  automatically load the decoder"
  (<https://learn.microsoft.com/en-us/windows/win32/medfound/processing-media-data-with-the-source-reader>).
  **[doc]**
- `MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING` performs YUV-to-RGB32 conversion
  "in software, and are not optimized for playback"
  (<https://learn.microsoft.com/en-us/windows/win32/medfound/mf-source-reader-enable-video-processing>).
  **[doc]**
- `MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING` (Windows 8 and later)
  inserts a video processor, falling back to the Transcode Video Processor
  (XVP), and "some conversions can be performed in hardware using the GPU"
  (<https://learn.microsoft.com/en-us/windows/win32/medfound/mf-source-reader-enable-advanced-video-processing>).
  **[doc]**
- Hardware decoders are not used by default. The application sets
  `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS` to allow them
  (<https://learn.microsoft.com/en-us/windows/win32/medfound/mf-readwrite-enable-hardware-transforms>).
  **[doc]** Whether a given machine has a hardware MJPEG decoder MFT: not
  found in Microsoft's documentation (pages searched: the source reader
  overview, the attributes above; `.../medfound/mjpeg-decoder` returned no
  page).
- Cost and the formats it yields: not measured; there is no Windows machine
  in this research.
- nokhwa 0.10.11 sets `MF_READWRITE_DISABLE_CONVERTERS` to true
  (nokhwa-bindings-windows 0.4.6 `src/lib.rs` L470). With converters off,
  the reader cannot insert the decoder, so Garim gets JPEG bytes through
  nokhwa. Letting the system decode on Windows therefore needs capture code
  of Garim's own, or a change to nokhwa. **[src]**
- Chromium on Windows uses IMFCaptureEngine. Its comment says
  "IMFCaptureEngine inevitably performs the video frame decoding itself",
  and it maps an MJPG source to an I420 sink, or to NV12 on its hardware
  path (`media/capture/video/win/video_capture_device_mf_win.cc` L409-460).
  It also marks an "NV12" source with full range 0..255 as `maybe_fake`
  ("0..255 range NV12 is usually just an unpacked MJPG", L1225-1236).
  **[src]**

### Linux

- libv4l's `libv4lconvert` decodes MJPEG, with its own tinyjpeg or with
  libjpeg when built `HAVE_JPEG` (v4l-utils `lib/libv4lconvert/jpeg.c`
  L22-75; `libv4lconvert.c` L785). Its licence is LGPL-2.1-or-later (file
  header), which is on the allow list. **[src]**
- The `v4l` crate reaches libv4l only through its `libv4l` feature, which
  links `v4l-sys` (v4l 0.14.0 Cargo.toml `[features]`). nokhwa-bindings-linux
  0.1.4 enables `v4l2-sys` only (Cargo.toml L47-49). It does not use libv4l.
  **[src]**
- Chromium, OBS and libwebrtc do not use libv4l; each decodes itself (below).

### What comparable projects do

| Project | Where MJPEG is decoded | Decoder | Output | Payload length |
| --- | --- | --- | --- | --- |
| Chromium, Linux | `video_capture_device_client.cc` L454-466 `libyuv::ConvertToI420`, which calls `MJPGToI420` for `FOURCC_MJPG` (libyuv `convert_to_i420.cc` L481-486) | libjpeg-turbo, through libyuv's `MJpegDecoder` | I420, BT.601 (comment L454) | trimmed to `bytesused` (`v4l2_capture_delegate.cc` L1115, L184-191) |
| Chromium, Linux, choice of format | MJPEG is preferred above 640x480 (`v4l2_capture_delegate.cc` L70-98, L379-381) | | | |
| Chromium, Windows | IMFCaptureEngine (MF) | system | I420, or NV12 on the hardware path | |
| OBS, Windows (win-dshow) | `win-dshow.cpp` L494-515, L554-555 | FFmpeg `AV_CODEC_ID_MJPEG`, hardware decode optional (`ffmpeg-decode.c` L25-84) | planar YUV to libobs | |
| OBS, Linux (linux-v4l2) | `v4l2-input.c` L261-262 → `v4l2-decoder.c` L29, L85-122 | FFmpeg MJPEG | I420/I422/I444 from YUVJ, converted to RGB on the GPU (`libobs/data/format_conversion.effect` `I420_Reverse` and others) | `buf.bytesused` (L262) |
| libwebrtc (Chrome's WebRTC; Firefox's copy) | `video_capture_impl.cc` L229-235 `ConvertToI420` → `webrtc_libyuv.cc` L437-438 `libyuv::MJPGToI420` | libjpeg-turbo via libyuv | I420 | V4L2: `buf.bytesused` (`video_capture_v4l2.cc` L469-470) |
| Firefox | DirectShow MJPG → `kMJPEG` (`third_party/libwebrtc/modules/video_capture/windows/sink_filter_ds.cc` L215-217); PipeWire `mjpg` (`.../linux/video_capture_pipewire.cc` L342-347); then the libwebrtc path above | libjpeg-turbo via libyuv | I420 | |

The precedents split two ways:

- **Decode in the application, on the CPU, with a libjpeg-turbo-class
  decoder:** Chromium on Linux, libwebrtc and Firefox on every system, and
  OBS (through FFmpeg).
- **Let the system decode:** Chromium on Windows, through MF's capture
  engine.

All of these read frames from the device themselves. None of them
decodes through libv4l.

Libyuv's `ValidateJpeg` searches only the last 1,024 bytes for the
end-of-image marker (`mjpeg_validate.cc` L58), so it relies on the trimmed
length. This is the precedent for A6 to cut each frame to V4L2's `bytesused`
rather than decode nokhwa's whole mapped buffer. **[src]**

---

## 3. Pixel conversion

| Crate | Version, date, licence [meta] | SIMD [src] | Buffers [src] | Range and matrix [src] | Formats Garim needs |
| --- | --- | --- | --- | --- | --- |
| `yuv` (repository awxkee/yuvutils-rs; the crate named `yuvutils-rs` is the old name, last 0.8.3, 2025-04-17) | 0.8.21, 2026-11-23, `BSD-3-Clause OR Apache-2.0` | x86: SSE and AVX2 with runtime detection (`yuv_nv_to_rgba.rs` L181); AVX-512 only on nightly (`nightly_avx512`); aarch64: NEON, plus `rdm` detected at runtime (L108-113) | caller `&mut [u8]` plus stride; no `vec!` outside `#[cfg(test)]` in `yuv_nv_to_rgba.rs`, `yuv_to_rgba.rs`, `yuy2_to_rgb.rs`, `yuy2_to_yuv.rs` | `YuvRange::{Limited, Full}` and `YuvStandardMatrix::{Bt601, Bt709, Bt2020, ...}` passed on every call (`yuv_support.rs` L228-277) | `yuyv422_to_bgra` (`yuy2_to_rgb.rs` L356), `yuyv422_to_yuv420` (`yuy2_to_yuv.rs` L375), `yuv_nv12_to_bgra` (`yuv_nv_to_rgba.rs` L1203), `yuv420_to_bgra` (`yuv_to_rgba.rs` L900), 4:2:2 planar to BGRA. Pure Rust; dependency `num-traits` only by default; MSRV 1.82; `fuzz/` in the repository. The README's numbers say it matches or beats libyuv **[readme]** |
| `dcv-color-primitives` (AWS) | 1.0.0, 2026-01-30, `MIT-0` | x86 SSE2 and AVX2 (AVX2 is switched off on AMD CPUs, `cpu_info.rs` L170-171); NEON only for RGB-to-YUV and RGB shuffles; NV12 and I420 to RGB have no NEON kernel (`convert_image/neon.rs` function list; README L20-21) | caller buffers | BT.601 and BT.709, limited and full (`color_space.rs` L27-43) | no YUY2 source at all (README L24-34; `PixelFormat` has no YUYV); NV12 and I420 to BGRA. No `fuzz/` |
| `ezk-image` | 0.4.3, 2026-03-17, `MIT` | AVX2, AVX-512 and NEON modules (`src/vector/`) | `convert(&dyn ImageRef, &mut dyn ImageMut)` (lib.rs L96); the multi-threaded path allocates (`multi_thread.rs` L94, L106); defaults pull `rayon`, `num_cpus` and `fir` | `YuvColorInfo { transfer, primaries, space, full_range }` (`color/mod.rs` L16-24) | I420, I422, NV12, YUYV, BGRA (features). 62k downloads; no `fuzz/` |
| `libyuv` (colourful-rtc) | 1.0.0, 2024-08-22, `MIT` (wrapper); libyuv itself is BSD-3 | libyuv's | | | `build.rs` L66 downloads prebuilt binaries from GitHub releases. That breaks `rust.md` ("no `build.rs` network"), so it is excluded |
| `libyuv-sys` | 0.0.0, 2026-09-17, 21 downloads, no repository | | | | not usable |
| nokhwa-core's converters | Apache-2.0 | none found | `buf_yuyv422_to_rgb(&[u8], &mut [u8])` (`types.rs` L1618) | not searched | RGB only. Its range and matrix handling was not checked |

What comparable projects use:

- Chromium and libwebrtc convert with libyuv (C/C++; BSD-3).
- OBS converts YUV to RGB in GPU shaders (`format_conversion.effect`).

No Rust project was found that both captures from a webcam and uses `yuv`
or `dcv-color-primitives`. Searched: the reverse-dependency pages were not
fetched. That search is still to do if the ADR wants usage evidence.

Range: JPEG from a webcam is full range BT.601 (the `yuv` crate's own doc
says "If you want to encode/decode JPEG YUV use Bt.601 + Full Range",
`yuv_support.rs` L270). Chromium also expects MJPEG-derived NV12 to be
full range (MF L1227-1228). **[src]** So the colour range and matrix have to
travel with the frame as fields. The roadmap already lists this for the
freeze after 0.8.

---

## 4. Comparison and shortlist

### Decoders

| | zune-jpeg 0.5.15 | jpeg-decoder 0.3.2 | turbojpeg 1.5.1 (libjpeg-turbo 3.1.0) | mozjpeg 0.10.13 |
| --- | --- | --- | --- | --- |
| Licence allowed today | yes | yes | no: IJG in the bundled C, not in the declared licence | no: IJG |
| No C toolchain | yes | yes | no: CMake and cc; NASM for SIMD on x86 | no |
| SIMD x86-64 / ARM64 | AVX2 / NEON, runtime detected | SSSE3 / nightly only | yes / yes | yes / yes |
| Caller buffer | yes | no | yes | partly (`Vec`s) |
| Allocation per frame | 17 allocations, 142 KB [run] | 3,269 allocations, 14 MB [run] | none on the Rust side [run]; `malloc` per image in C [src] | `malloc` per image in C (libjpeg design) |
| YUV without RGB | interleaved YCbCr 4:4:4 [run]; planar only in 0.5.16-rc3 | interleaved (`ColorTransform::None`) | planar (`decompress_to_yuv`) | planar (`read_raw_data`) |
| Missing DHT without `AVI1` | fails [run]; fix merged, unreleased | fails [run] | decodes [run] | decodes [src] |
| Padding after EOI | fine [run] | fine [run] | fine [run] | not run |
| 720p, M1 | 3.95 ms | 7.51 ms | 2.39 ms (BGRA), 2.00 ms (YUV) | not run |
| Fuzzing | own CI fuzz; OSS-Fuzz through image-rs | `fuzz/`, `fuzz-afl/` | OSS-Fuzz (libjpeg-turbo) | not checked |
| RustSec | none | none | none | 2020-0165, patched |

### Shortlist for "Considered Options"

1. **zune-jpeg, pinned, with Garim adding a missing DHT.** The best fit for
   the licence and the toolchain. Two gaps need a decision:
   - It allocates per frame. That needs an exception like ADR-0008's,
     confined to the capture thread with its cost in `BUDGETS.md`, because
     no candidate decodes without allocating.
   - A frame with no DHT and no `AVI1` fails in every published version.
     Garim can insert the standard Annex K.3 tables before SOS (or an APP0
     `AVI1` segment) into a reused buffer. A golden test would cover it,
     until a release carries PR #507.
   Pin `=0.5.15`, or a later stable once it is out (issue #496).
2. **turbojpeg (libjpeg-turbo).** Fastest. It has true planar YUV output
   into caller buffers and handles missing DHT natively. Costs:
   - IJG enters the licence list, so `deny.toml` changes on the
     maintainer's approval, and the crate needs a clarification because its
     declared licence omits the bundled code.
   - CMake, plus NASM on x86, in every CI and release build.
   - It is the libjpeg-turbo that Chromium, libwebrtc and Firefox use.
3. **Let the system decode where it can.** macOS already does (ADR-0013).
   - Windows: an MF Source Reader that asks for NV12. This needs Garim's own
     Media Foundation capture, since nokhwa turns converters off.
   - Linux: libv4l (LGPL-2.1-or-later), with nokhwa unable to reach it.
   - Chromium does this on Windows only. No project examined does it on
     Linux.
4. **Not shortlisted:**
   - jpeg-decoder: maintenance mode, NEON only on nightly, allocates
     heavily.
   - mozjpeg: IJG, and no gain over turbojpeg.
   - image: adds a full input copy to zune-jpeg.
   - the libyuv crate: its `build.rs` downloads binaries.

### Pixel conversion

The shortlist is **`yuv`**. It is the only candidate with YUY2, NV12 and
I420 to BGRA together, with explicit range and matrix on every call, caller
buffers, NEON and AVX2 on stable, and a fuzz directory. Its licence,
`BSD-3-Clause OR Apache-2.0`, is allowed.

- `dcv-color-primitives` is the alternative. It is backed by AWS, but it
  has no YUY2 and no NEON for YUV to RGB, which leaves Apple-silicon Macs
  and Windows-on-Arm scalar.
- `ezk-image` has thin usage and a `dyn` API.

### Not measured or not found

- Any number on a 2018-class x86 CPU.
- The cost of MF's decoder or hardware MJPEG MFT availability.
- Whether real UVC webcams send `AVI1`. The S3 webcam's frames were never
  inspected, and inspecting them would be a camera check under
  `engineering.md`.
- libjpeg-turbo C CVEs.
- Rust users of `yuv` and dcv in capture code.
