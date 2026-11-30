# Capture crates on Windows and Linux; v4l; zune-jpeg to yuv; MF precedents (2026-11-30)

Method: crate sources downloaded from crates.io into
`scratchpad/a6w/src-<crate>-<version>/` and read, not built or run. Each crate's
commit is from its `.cargo_vcs_info.json`. Release dates and licences come from
the crates.io API (2026-11-30). Repository activity comes from `gh api`.
"Req" numbers refer to ADR-0013's list:

1. One device format gives size, pixel format and rate.
2. No abort or panic.
3. Formats are listed without configuring the device.
4. The native fourcc is reported as it is.
5. One slot, newest frame wins, no copy before conversion.
6. Timeout.
7. Release within a second.
8. No unwrap on drop.
9. No allocation per frame.
10. crates.io only, licence on the allow list, stable Rust.

## Q1. Candidate crates

### cameras 0.3.2 (2026-05-16; MIT OR Apache-2.0; `matthewjberger/cameras@64ade44809ba`, `crates/cameras`)

Dependencies: `windows` 0.58 and `v4l` 0.14 for the backends, `zune-jpeg` 0.4,
`bytes`, `crossbeam-channel`. `tokio` is optional and used only by the `rtsp`
feature (Cargo.toml L63-75, L134-145, L150-159, L194-201). No C code and no
build script of its own; on Linux, `bindgen` comes in through `v4l`.

**Windows (`src/windows.rs`)**
- Format choice:
  - The size is the first native type of that size, or the closest one
    (L501-568).
  - The frame rate comes from that same type (L528-533).
  - The subtype is whatever the caller asks for (L387). It goes into a
    partial output type (L392-430), so Media Foundation picks the native
    type itself.
  - Fails req 1.
- Video processing is switched on (`MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING`,
  L338-340), so Media Foundation decodes Motion-JPEG.
- Unknown subtypes are reported as `Mjpeg` (L721-733). Fails req 4.
- `probe` activates the source and builds a reader, but does not set a type
  (L74-81, L345-362). Passes req 3.
- Frames:
  - `ReadSample` is synchronous and blocking (L620-631).
  - Each frame is copied: `ConvertToContiguousBuffer`, then `.to_vec()`
    (L636, L662), then `Bytes::copy_from_slice` once per plane (L574-591).
    That is two to three copies and allocations per frame. Fails reqs 5
    and 9.
  - Frames go into a `bounded(3)` channel with `try_send` (L85, L245). When
    the channel is full the newest frame is dropped, which fails req 5.
- Timeout:
  - `next_frame(timeout)` uses `recv_timeout` (`camera.rs` L46-52).
  - The worker itself has no timeout, and Drop joins it (L54-61). If the
    camera stops delivering, `drop` blocks inside `ReadSample`. Fails req 7.
- Teardown order: the locals are `_com`, then `_mf`, then `source`, then
  `reader` (L199-228). Rust drops them in reverse, so the reader and source
  are released before `MFShutdown` (L801-809) and `CoUninitialize`
  (L780-786).
  - `IMFMediaSource::Shutdown` is never called (a grep for `.Shutdown(`
    finds nothing).
- Panics: the worker is wrapped in `catch_unwind` (L96-106). No `unwrap` or
  `expect` in `windows.rs`.
- Verdict: usable only with gaps in reqs 1, 4, 5, 7 and 9, so effectively
  a rewrite.

**Linux (`src/linux.rs`)**
- `set_format(w, h, fourcc)` (L110-118). `set_params` is never called, so
  the frame rate is not set at all; the requested rate is just echoed back
  (L149). Fails req 1.
- Unknown fourccs are reported as `Mjpeg` (L292-302). Fails req 4.
- The stream comes from v4l's `MmapStream::next()`. The whole mapped buffer
  is used and `bytesused` is ignored (`_meta`, L243-249). So a Motion-JPEG
  frame's length is lost, the same fault S3 found in nokhwa.
- Each frame is copied (L273-290).
- No `set_timeout`, so `next()` blocks forever and Drop's join can hang
  (L37-44). Fails reqs 6 and 7.
- It inherits v4l's panics on drop (see Q2).
- Verdict: not usable.

### shiguredo_video_device 2026.4.0 (2026-11-05; Apache-2.0; `shiguredo/video-device-rs@29b2f2280b9d`)

Build dependencies: `bindgen` 0.72, `cc` 1.4 and `pkg-config`. On Linux it
compiles C (`video_v4l2.c`, optionally `video_pipewire.c`) (build.rs L40-56,
L94-122, L147-155). Windows is pure Rust on `windows` 0.62 (Cargo.toml
`[target."cfg(windows)"]`).

**Windows (`src/capture_mf.rs`)**
- Format choice:
  - The reader is created with no attributes (L309-311). Converters stay at
    the default (on) and the video processor is off.
  - It asks for NV12, then YUY2, then I420 as a partial type with the
    caller's w×h×fps (L313-376). Media Foundation picks the native type.
  - Motion-JPEG cannot be requested (`types.rs` L391-397). An MJPEG-only
    720p30 mode only works if the reader decodes it to NV12.
  - Size, format and rate do not come from one listed format. Fails req 1.
- Frames:
  - Callback only, with no queue and no timeout (L38, L407-458).
  - Planes are handed out from the locked buffer without a copy (L484-592).
  - The stride is assumed to equal the width (L531-532), which ignores the
    real pitch.
  - `ReadSample` errors are swallowed in a 1 ms sleep loop (L435-439), so a
    lost device never surfaces. Fails reqs 2 and 6 in spirit.
- Teardown: Drop does `stop()` (joins the thread, L112-133), then
  `media_source.Shutdown()`, then releases the session, then `MFShutdown`
  (L203-217). `CoUninitialize` runs afterwards when the guard field drops.
  The order is correct.
  - `stop()` blocks until a pending `ReadSample` returns.
  - It prints to stderr with `eprintln!` (L127).
- Listing: activates the source and builds a reader, then shuts it down
  (`device_mf.rs` L56-122). Passes req 3.
- Allocation: none in Rust per frame.
- Verdict: usable with gaps in reqs 1, 4 (MJPEG not reportable), 6 and the
  stride.

**Linux (`src/video_v4l2.c`, C)**
- `S_FMT` without a rate, then a best-effort `S_PARM` whose result is
  ignored (L452-496).
- MJPEG is exposed only with the `mjpeg` feature (L17-27, L633-642). It is
  cut to `min(bytesused, length)` (L586-593), raw and undecoded.
- `select` with a 1 s timeout, but the loop just continues and the caller
  gets nothing (L536-566). Callback only.
- Verdict: not usable. C build and `bindgen`, no timeout reaches the
  caller, rate not tied to the format.

### ccap-rs 1.6.0 (2026-03-21; MIT; `wysaid/CameraCapture@35c1c1e940af` "dirty", `bindings/rust`)

Bindings over a vendored C++ library, built by `cc` and `bindgen` 0.68
(Cargo.toml, build.rs L168-177).

**Windows**
- The default backend is DirectShow. "auto" resolves to DirectShow, and MSMF
  is used only on request or with `CCAP_WINDOWS_BACKEND`
  (`native/src/ccap_core.cpp` L238-257).
- MSMF backend (`ccap_imp_windows_msmf.cpp`):
  - Video processing is on (L328), and MJPG is listed as compressed or
    Unknown (L84).
  - It picks the closest size, then a pixel format among those, and takes
    the rate from that native type (L499-575). It then sets a partial output
    type (L403-425).
  - Frames are zero-copy on the locked buffer, but each one does a
    `make_shared<FakeFrame>` (L822).
  - Frames go into a queue of 3 that drops the oldest (`ccap_imp.cpp`
    L178-200, `ccap_core.h` L48). `grab(timeout)` exists (L134-163).
  - `stop()` flushes and joins (L866-885).
  - `close()` releases the reader, then calls `Shutdown` on the source
    (L893-901). The destructor then calls `MFShutdown` (L152-155).
  - COM is initialised once in a static and never uninitialised (L162-176).
- Verdict: closest in behaviour, but it is a C++ build with `bindgen` and
  the default backend is DirectShow. Not usable under req 10 (no C
  toolchain, ADR-0016's drivers).

**Linux (`ccap_imp_linux.cpp`)**
- MJPEG maps to `Unknown` (L39), and `assert(pixelFormat != Unknown)`
  (L548) guards frame delivery. So there is no 720p30 on MJPEG-only
  webcams.
- `S_FMT` failures are only logged (L365-366).
- Verdict: not usable.

### Others
- **nokhwa 0.11**: not on crates.io; the newest release is 0.10.11
  (2026-05-15, crates.io API). The 0.10 line is what S3 measured.
- **kamera 0.0.2** (2023-08-13): `unwrap` and `expect` throughout its
  Windows code (`win_mf/mf.rs` L20, L77-100, L176-186, `expect` in Drop
  L248-249). On Linux it does `set_format(...).unwrap()` (L77-78). Not
  usable.
- **eye-hal 0.2.0** (2023-10-28):
  - Linux is built on `v4l` 0.14.
  - Windows uses `uvc` (libuvc, C) (Cargo.toml targets), which does not
    serve ordinary Windows webcam drivers.
  - Not usable.
- **rscam 0.5.5** (2019-05-07): Linux only and unmaintained. It does have
  `bytesused` (lib.rs L601). Not considered further.
- **windows-capture 2.0.1**: screen and window capture only (`src/` has
  graphics_capture_api, dxgi_duplication_api, monitor, window). Not a
  camera crate.
- **media-foundation wrappers**: crates.io has no crate named
  `media-foundation` (the API returned nothing).
- **linuxvideo 0.3.5** (2025-07-15; 0BSD, on the allow list;
  `SludgePhD/LinuxVideo@b02f5bfaa196`; repo last pushed 2025-07-15, 2 open
  issues):
  - No build script; it uses `uoctl` 1.0.1 (0BSD), `libc`, `log` and
    `bitflags`.
  - `ReadStream::dequeue` hands out a view cut to `bytesused`
    (`stream.rs` L214-242, L326-333), with `raw_buffer()` for the whole map
    (L311-323).
  - It is `AsFd` (L286-291), so a caller can `poll` with a timeout. Its own
    dequeue blocks.
  - Drop does `STREAMOFF`, ignoring the error (L271-277), then `munmap`s and
    logs on failure (L115-127). Nothing panics on drop.
  - Gaps:
    - Panics: `Format::from_raw(..).unwrap()` (lib.rs L291),
      `from_utf8(..).unwrap()` on driver strings (L828-829),
      `unreachable!` on an unknown frame-size type (format.rs L335).
    - The deref slice `[..bytesused]` panics if a driver reports
      `bytesused` greater than the buffer length (stream.rs L331).
    - No `REQBUFS(0)` on drop.
  - Verdict: usable with gaps; a bindgen-free alternative to `v4l`.
- **linux-video 0.1.1** (2023-08-05, MIT): its core depends on `nix` 0.26,
  `dcv-color-primitives` and others (crates.io dependencies API), with no
  bindgen. Not read further: little activity.

## Q2. v4l 0.14.0 (latest; 2023-05-12; MIT; `raymanfx/libv4l-rs@867d9b122fde`)

**Maintenance**
- The repository was last pushed on 2024-10-09. The last commit is
  30f6dbaeed5c (2024-10-05), and nothing has been released since 0.14.0.
- 28 open issues.
- `bytesused`: issue #120 (closed 2024-12) ends with "I should be checking
  the Metadata.bytesused". The crate leaves it to the caller.
- Timeouts: #16 and #48 (blocking on unplug), both closed. #98 is a panic
  in `control.rs:172`.

**Behaviour (`src/io/mmap/stream.rs`)**
- `next()` returns the whole mapped buffer and, separately,
  `Metadata.bytesused` (L190-209, L179-185). The caller must cut the frame.
- `dequeue` polls with the timeout set by `set_timeout` and returns
  `TimedOut` (L160-168).
- `set_timeout` unwraps an i32 conversion (L74-76).

**Panics**
- Drop panics on any `STREAMOFF` error other than ENODEV (L92-107).
- Arena Drop panics on `munmap` or `REQBUFS(0)` errors (`arena.rs`
  L121-141).
- `Handle` Drop does `close(fd).unwrap()` (`device.rs` L421-425).
- `From<v4l2_pix_format>` uses `expect` on unknown field, colorspace,
  quantization or transfer values (`format/mod.rs` L123-137). That covers
  `format()` and `set_format()` whenever the kernel returns a value the enum
  lacks.
- `Description` does `from_utf8(..).unwrap()` (`format/description.rs`
  L58-60).
- So under req 2 and req 8, a backend on `v4l` must avoid its Drop impls
  (for example by `mem::forget` plus its own ioctls) or accept these
  panics.

**Build**
- `v4l2-sys-mit` 0.3.0's build.rs runs `bindgen` 0.65.1 on `wrapper.h`
  (`#include <linux/videodev2.h>`) (build.rs L1-16, Cargo.toml
  build-dependencies).
- That needs libclang and the kernel UAPI headers on the build machine.
- The only alternative feature, `libv4l`, uses `v4l-sys`, which needs
  libv4l and pkg-config (Cargo.toml `[features]`).
- Bindgen-free alternatives:
  - `linuxvideo` (above).
  - `v4l2r` 0.0.8 (2026-07-30) also runs `bindgen` 0.72.1 (build.rs
    L45-49). Its licence is a `license-file` only (MIT text without an SPDX
    field), so `cargo deny` would need a clarification.

**Garim today**
- `Cargo.lock` at b489a068 already has `v4l` 0.14.0 (L4522-4530),
  `v4l2-sys-mit` 0.3.0 (L4533-4539), `bindgen` 0.65.1 (L443-463) and
  `clang-sys` 1.9.1 (L762-770), all through `nokhwa-bindings-linux` 0.1.4
  (L2786-2794).
- CI installs `libclang-dev` on the Linux clippy jobs and the nextest jobs
  (`.github/workflows/ci.yml` L52, L84).
- So the build works today. Removing nokhwa while keeping `v4l` keeps the
  `bindgen` and libclang requirement; switching to `linuxvideo` removes it.

## Q3. zune-jpeg 0.5.15 to yuv 0.8.21 (`etemesi254/zune-image@31d81fed7551`; `awxkee/yuvutils-rs@d29194cdf570`)

**zune-jpeg output colour spaces**
- 0.5.15 offers Luma, RGB, RGBA, BGR and BGRA, plus YCbCr as a passthrough
  (`worker.rs` L36-125).
- YCbCr output goes through `copy_removing_padding`, which writes 3
  interleaved bytes per pixel after upsampling (`worker.rs` L36-39,
  L167-182). That makes it interleaved 4:4:4.
- AVX2 and NEON colour conversion exist only for RGB and RGBA. BGR and BGRA
  always use the scalar path (`color_convert.rs` L64-101).
- Planar, non-upsampled output exists only in 0.5.16-rc3:
  `JpegDecoder::raw_output()` returns a `RawDecodeSession` with per-plane
  layout (`decoder.rs` L609-660, L1830-1843; `zune-image@b71f4180ae2b`).

**What yuv accepts**
- No function takes interleaved 3-byte YCbCr.
- `ayuv_to_rgba` and the related functions need 4 bytes per pixel
  (`ayuv_to_rgb.rs` L46, L78, L223-271).
- The planar functions are:
  - `yuv444_to_bgra(&YuvPlanarImage, …)` (`yuv_to_rgba.rs` L1105)
  - `yuv422_to_bgra` (L1036)
  - `yuv420_to_bgra` (L900)
  - `yuv_nv12_to_bgra` (`yuv_nv_to_rgba.rs` L1203)
- Towards NV12 or I420: `bgra_to_yuv_nv12` (`rgba_to_nv.rs` L1466),
  `bgra_to_yuv420` (`rgba_to_yuv.rs` L1370), and the packed route
  `yuv444_to_yuyv422` (`yuv_to_yuy2.rs` L526) followed by
  `yuyv422_to_yuv420` (`yuy2_to_yuv.rs` L375).
- There is no planar 4:4:4→4:2:0 or 4:2:2→4:2:0 function (grep of
  `pub fn *444*/*422*_to_(yuv|nv)` finds only the YUYV-family functions).
- Sizes are checked and returned as `Err` (`yuv_to_rgba.rs` L387-388).

**Routes, counted as passes over the image after entropy decoding and IDCT**

| Route | To BGRA | To NV12 or I420 |
| --- | --- | --- |
| (a) zune decodes straight to BGRA | 1 pass, colour conversion fused into the decoder, scalar | +1 pass: `bgra_to_yuv_nv12` |
| (a') zune decodes to RGBA (SIMD) | 1 pass; only works if Garim's renderer accepts RGBA, otherwise +1 swizzle | +1 pass: `rgba_to_yuv_nv12` |
| (b) 0.5.15 YCbCr output | interleaved 4:4:4 write (1), Garim's own de-interleave into 3 planes (2), `yuv444_to_bgra` (3) | (1), (2), `yuv444_to_yuyv422` (3), `yuyv422_to_yuv420` (4); or go through BGRA |
| (c) 0.5.16-rc3 raw 4:2:2 planes | plane write (1), `yuv422_to_bgra` (2) | (1) plus a chroma row-drop or average for I420, Garim's own code (2) |

Route (b) is never cheaper than (a). Planar YCbCr without upsampling waits
for 0.5.16.

## Q4. Media Foundation source reader precedents for Motion-JPEG

**OpenCV** (`opencv/opencv@df9da57e4f9b`, 2026-07-20, the last commit to
`modules/videoio/src/cap_msmf.cpp` on 4.x; identical to `scratchpad/rt4/msmf.cpp`)

Reader attributes:
- `MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS` is on by default, controlled by
  the environment variable `OPENCV_VIDEOIO_MSMF_ENABLE_HW_TRANSFORMS`
  (L976-979).
- `MF_SOURCE_READER_DISABLE_DXVA = false` (L980).
- `ENABLE_VIDEO_PROCESSING = false` and
  `ENABLE_ADVANCED_VIDEO_PROCESSING = true` (L981-982).
- Optionally a D3D manager (L986-993).
- An async callback (L1240-1243).

Output type:
- It picks the best native type, sets that native type first, and then sets
  the converted type (comment "we select native format first and then our
  requested format (related issue #12822)", L1145-1190).
- The converted type is RGB24 (RGB32 in hardware mode) or YUY2, never NV12
  (L1155-1176). Media Foundation does the decoding.

Waiting and teardown:
- Waits on an event with 10 s (L553-561, L1817).
- `close()` releases the reader (L918-931).
- `MFShutdown` is commented out and only `CoUninitialize` runs (L396).

So OpenCV is a second precedent for Media Foundation decoding with
converters on. Unlike Chromium, it converts to RGB or YUY2, not NV12.

**Others**
- **Qt Multimedia** (`qt/qtmultimedia@7a907ff8ca1c`, `qwindowsmediadevicereader.cpp`)
  is a counter-precedent:
  - Async reader with no converter attributes (L91-101).
  - It sets the chosen native type itself as the current type (L180-186).
  - So MJPG reaches the app as `Format_Jpeg` (`qwindowsmultimediautils.cpp`
    L55).
- **OBS**: code search for `IMFSourceReader` in obsproject/obs-studio and
  for `MFCreateSourceReaderFromMediaSource` in libdshowcapture returns 0
  hits (GitHub code search, default branch; the index may lag). OBS
  captures through DirectShow and decodes with FFmpeg (see
  `mjpeg_decoders_and_conversion.md`).
- **FFmpeg**: `libavdevice` at `FFmpeg/FFmpeg@0dbd789931b5` has `dshow*.c`
  and `vfwcap.c`, and no Media Foundation capture device.

**Windows N**: N editions ship "except for media-related technologies,
Windows Media Player, and certain preinstalled media apps" until the Media
Feature Pack is installed
(https://support.microsoft.com/en-us/topic/media-feature-pack-list-for-windows-n-editions-c1c6fffa-d052-8338-7a79-a4bb980a700a).
The page does not name Media Foundation or codecs explicitly.

## Not verified
Nothing was built or run. Whether Media Foundation's MJPEG→NV12 decode and
hardware transforms are present on a given machine. linux-video-core's
source was not read.
