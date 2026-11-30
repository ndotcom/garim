# Shared-types freeze: precedents for the seven open hard calls

Research for the `garim-core` type freeze (gap analysis: `types-freeze-gaps.md` in
this scratchpad). Read-only; nothing in the repository was changed, no camera used.
Date of reading: 2026-11-30.

Convention: **Fact** = what a primary source says, cited. **Proposal** = my own
recommendation, marked. "Not found" lists the searches tried.

## Sources and pinned revisions

Line numbers below refer to these revisions. Abbreviations in brackets.

| Project | Revision | Abbrev. |
| --- | --- | --- |
| OBS Studio | `6b658101861d406e6e5c0e2d3c99fa094a0bfde4` | [OBS] |
| Chromium (`chromium/src`) | `a03d829ba978402f9b0459cd2ad34a569e40e124` | [CR] |
| libwebrtc (`webrtc/src`) | `1bf10d5dd610837834957cf642900a91aa77b237` | [WRTC] |
| GStreamer (monorepo) | `40a3f275171c0e21b60ef3baffac0715093c4eea` | [GST] |
| FFmpeg | `0dbd789931b58756c31ed61a685bdb9f2eadbc5d` | [FF] |
| Rust (`rust-lang/rust`) | tag `1.100.1` (the stable release `rustc --version` reports here) | [RUST] |
| v4l2loopback | `480d12b1f4dfaf7df1c3832e3941536fa79c3677` | [V4L2LB] |
| akvirtualcamera | `9cf77ae6379e5f635255f4b377478d388a46a3b2` | [AKVC] |
| `yuv` (yuvutils-rs, crate 0.8.21) | `d29194cdf5708c4b828c756d46c3fffc996a61a9` | [YUV] |
| `dcv-color-primitives` | `9f56a41a13aec0babe405f9e429d57cf0e369cd2` | [DCV] |
| `ezk-image` | `ce08c10c9bc879b2d514828656a6aed85ae076b9` | [EZK] |
| tokio | `0dfdc6ac20029a0c0271626379504318d4f1c7f2` | [TOKIO] |
| quanta | `1e2505d0457ed394ab3c89187cee53b951536726` | [QUANTA] |
| triple-buffer | `7a52ce2e63cccb4c87525ef38984668432f4cdef` | [TB] |
| ringbuf | `409b9cfe687e7447296676b7b432f7fca25757b6` | [RB] |
| iceoryx2 | `86d567bf580bc6d5731adb23bda033761cdd4cb1` | [ICE] |
| wgpu | `7d6a6fce9993b6df8b9a5a329e2f7b2b776f9704` | [WGPU] |
| OpenCV | `885513e640a5e45bfb8834233ded0db4a5236325` (4.x) | [OCV] |
| Apple SDK headers | MacOSX SDK 27.0 in the local Xcode (`xcrun --show-sdk-path`) | [SDK] |

Web documents (fetched 2026-11-30): W3C Media Capture and Streams editor's draft
<https://w3c.github.io/mediacapture-main/> (Last-Modified 2026-11-19) [GUM]; Linux
kernel V4L2 docs at docs.kernel.org; Microsoft Learn and the `MicrosoftDocs/sdk-api`
and `MicrosoftDocs/win32` sources on GitHub; man7.org `clock_gettime(2)`; macOS
`man clock_gettime` on this machine.

---

## 1. Colour metadata on a frame type

### What each precedent carries

- **OBS** carries metadata through, as a resolved matrix, not as an enum.
  `struct obs_source_frame` has `format`, `float color_matrix[16]`, `bool full_range`,
  `color_range_min[3]`, `color_range_max[3]` ([OBS] `libobs/obs.h:303-323`); the newer
  `obs_source_frame2` replaces the bool with `enum video_range_type range`
  (`obs.h:325-339`). Enums: `video_colorspace { DEFAULT, 601, 709, SRGB, 2100_PQ,
  2100_HLG }`, `video_range_type { DEFAULT, PARTIAL, FULL }`
  (`libobs/media-io/video-io.h:106-118`).
- **Chromium** carries a full `gfx::ColorSpace` on every `media::VideoFrame`
  (`ColorSpace()`/`set_color_space`, [CR] `media/base/video_frame.h:500-502`), with
  `MatrixID` (BT709, SMPTE170M, ...) and `RangeID { INVALID, LIMITED, FULL, DERIVED }`
  (`ui/gfx/color_space.h:139-163`). Capture **normalises the pixel format** (the generic
  path converts to I420 with libyuv, `media/capture/video/video_capture_device_client.cc:416-433`)
  but keeps colour metadata as data.
- **libwebrtc** carries `std::optional<ColorSpace>` on `VideoFrame`
  ([WRTC] `api/video/video_frame.h:251`), with `MatrixID` (`kBT709=1`, `kUnspecified=2`,
  `kSMPTE170M=6`) and `RangeID { kInvalid, kLimited, kFull, kDerived }`; a default
  `ColorSpace` is all-unspecified, range `kInvalid` (`api/video/color_space.h:80-107`,
  `:171-174`).
- **GStreamer** carries `GstVideoColorimetry { range, matrix, transfer, primaries }` in
  `GstVideoInfo` ([GST] `subprojects/gst-plugins-base/gst-libs/gst/video/video-color.h:257-262`).
- **FFmpeg** carries `color_range`, `color_primaries`, `colorspace` (matrix) on `AVFrame`
  ([FF] `libavutil/frame.h:733-744`); unspecified values exist (`AVCOL_SPC_UNSPECIFIED = 2`,
  `AVCOL_RANGE_UNSPECIFIED = 0`, `libavutil/pixfmt.h:714`, `:758`).
- **Rust crates**:
  - `yuv` carries **nothing on the image**; range and matrix are **arguments** of every
    conversion: `yuv_nv12_to_bgra(&YuvBiPlanarImage, bgra, stride, range: YuvRange,
    matrix: YuvStandardMatrix, mode)` ([YUV] `src/yuv_nv_to_rgba.rs:1203-1210`;
    `YuvRange { Limited, Full }`, `src/yuv_support.rs:227-232`). The image struct holds
    only planes, strides and size (`src/images.rs:65-75`).
  - `dcv-color-primitives` folds matrix and range into one enum
    `ColorSpace { Rgb, Bt601, Bt709, Bt601FR, Bt709FR }` on `ImageFormat`
    ([DCV] `src/color_space.rs:27-43`, `src/lib.rs:353-360`).
  - `ezk-image` carries `ColorInfo::{RGB(RgbColorInfo), YUV(YuvColorInfo)}` on `Image`,
    where `YuvColorInfo` has `space`, `transfer`, `primaries`, `full_range: bool`
    ([EZK] `src/color/mod.rs:10-31`, `src/image.rs:5-12`).

**Where they disagree:** OBS, Chromium, libwebrtc, GStreamer, FFmpeg and ezk-image put
colour metadata on the frame; `yuv` keeps frames metadata-free and makes the caller
pass it at the one place it matters (the conversion). OBS stores the resolved 4x4
matrix; everyone else stores enums.

### Defaults when the camera says nothing

- **Size rule (601 for SD, 709 for HD):** GStreamer's `set_default_colorimetry` picks
  BT.709 limited when `height > 576`, else BT.601 limited, for any YUV format
  ([GST] `gst-libs/gst/video/video-info.c:144-185`). Microsoft's DXVA2 says the same:
  "For standard-definition content, treat as BT601. For high-definition content, treat
  as BT709. (... anything with a source height greater than 576 lines.)"
  (`DXVA2_VideoTransferMatrix_Unknown`,
  <https://github.com/MicrosoftDocs/sdk-api/blob/docs/sdk-api-src/content/dxva2api/ne-dxva2api-dxva2_videotransfermatrix.md> line 65).
- **Always 709:** Media Foundation: `MFVideoTransferMatrix_Unknown` — "Unknown transfer
  matrix. Treat as MFVideoTransferMatrix_BT709."
  (<https://github.com/MicrosoftDocs/sdk-api/blob/docs/sdk-api-src/content/mfobjects/ne-mfobjects-mfvideotransfermatrix.md> line 61).
  OBS maps `VIDEO_CS_DEFAULT` to 709 (`libobs/media-io/video-matrices.c:182-183`;
  `get_video_colorspace_name` names DEFAULT "Rec. 709", `video-io.h:236-241`), and its
  macOS capture returns DEFAULT when the format has no `YCbCrMatrix` extension
  (`plugins/mac-avcapture/OBSAVCapture.m:1102-1108`). Chromium's macOS capture falls back
  to `kColorSpaceRec709Apple` (BT.709, limited) when the buffer's colour space is not
  valid ([CR] `media/capture/video/apple/video_capture_device_avfoundation.mm:64-68`,
  `:1160-1173`).
- **Always 601 for webcams (V4L2):** the kernel says sRGB is "the colorspace used by
  most webcams", with default Y'CbCr encoding BT.601 and limited range, adding that "all
  current capture hardware supported by the kernel convert R'G'B' to limited range
  Y'CbCr" (<https://docs.kernel.org/userspace-api/media/v4l/colorspaces-details.html>,
  section 2.17.3). `V4L2_QUANTIZATION_DEFAULT` is "usually limited range for Y'CbCr"
  (`colorspaces-defs.html`). GStreamer mirrors that macro (limited for YUV unless JPEG
  colorspace; [GST] `gst-plugins-good/sys/v4l2/gstv4l2object.c:2376-2381`). FFmpeg's
  swscale default coefficients are BT.601 (`SWS_CS_DEFAULT 5` = `SWS_CS_ITU601`,
  [FF] `libswscale/swscale.h:460-464`).
- **Chromium Linux passes nothing:** the V4L2 delegate has a `BuildColorSpaceFromv4l2()`
  but passes an empty `gfx::ColorSpace()` with a TODO ([CR]
  `media/capture/video/linux/v4l2_capture_delegate.cc:1151-1168`, `:1232-1279`).
- **Range from the format code on Apple:** range is part of the four-character code
  (`'420v'` video range, `'420f'` full range, `'yuvf'` full-range 4:2:2,
  [SDK] `CoreVideo.framework/Headers/CVPixelBuffer.h:79-86`); the matrix is an
  attachment, `kCVImageBufferYCbCrMatrixKey`, "the color matrix for YCbCr->RGB"
  (`CVImageBuffer.h:73-75`). OBS reads range from the code (`OBSAVCapture.m:473-474`).

**Where they disagree:** with no metadata, Microsoft MF and OBS and Chromium-mac assume
BT.709; DXVA2 and GStreamer pick by height (>576 lines → 709); the V4L2 docs and
swscale assume BT.601 for webcams. For a 1280x720 webcam the first two groups say 709,
the V4L2 docs say 601. Range: all agree "limited" for YUV when unknown.

### What the macOS sink needs (BGRA versus NV12)

- Fact: for YCbCr buffers, the matrix (`kCVImageBufferYCbCrMatrixKey`), primaries and
  transfer function are attachments; a CGColorSpace can be synthesised only from an ICC
  profile or from all three of primaries, transfer and matrix
  ([SDK] `CVImageBuffer.h:73-90`, `:208-219`). For RGB (`'BGRA'`,
  `CVPixelBuffer.h:56`) the matrix key does not apply; colour is primaries/transfer or
  `kCVImageBufferCGColorSpaceKey` (`CVImageBuffer.h:45`).
- Fact (Garim): the extension takes a buffer only if
  `CMVideoFormatDescriptionMatchesImageBuffer(streamFormat, buffer)` holds, so a buffer
  with colour attachments that the plain description lacks is refused
  (`platform/macos/CameraExtension/FramePolicy.swift:70-84`).
- Fact (OBS): the OBS camera extension advertises 1920x1080 `kCVPixelFormatType_32BGRA`
  with `extensions: nil` ([OBS] `plugins/mac-virtualcam/src/camera-extension/OBSCameraDeviceSource.swift:52-60`),
  and its host creates the sample's format description with `NULL` extensions as well
  (`plugins/mac-virtualcam/src/obs-plugin/plugin-main.mm:434-435`) and sets no
  attachments on pooled buffers (`plugin-main.mm:357-365`, `:477-546`).
- So: a BGRA buffer from Garim's own `CVPixelBufferPool` with no attachments matches a
  BGRA description with no extensions (as OBS ships). An NV12 sink would need, at
  least, the range in the code (`420v`/`420f`) and a matrix attachment that the stream
  description also declares; otherwise consumers fall back to their own default (above,
  which disagrees).

### Conclusion (Proposal)

- (a) **BGRA after the capture trait** (recommended, see Q2): `Frame`, `FrameMut`,
  `FrameBuffer` and `OutputFrame` need **no colour field**. The capture backend needs the
  input's matrix and range only at its one conversion call, which is exactly the `yuv`
  crate's shape (arguments, not frame metadata). Each backend resolves them from the
  device: Apple code (`420v`/`420f`) plus `YCbCrMatrix` extension; V4L2
  `colorspace`/`ycbcr_enc`/`quantization`; MF `MF_MT_YUV_MATRIX`/`MF_MT_VIDEO_NOMINAL_RANGE`.
  When absent: limited range (all agree) and, for the matrix, a hard call the
  precedents split on; I would follow the source system's own documented default (Apple
  and MF: 709; V4L2: 601 for sRGB webcams) so that Garim matches what a browser shows
  for the same camera, and record it in A6's design. Core documents one sentence:
  "a `Bgra8` frame is 8-bit full-range sRGB-encoded RGB, no attachments", which B1
  declares as a BGRA stream with no extensions (as OBS does).
- (b) If NV12/YUY2 ever crosses the trait or is output: add two `Copy` enums with **no
  `Unknown` variant** — `ColorRange { Limited, Full }`, `ColorMatrix { Bt601, Bt709 }` —
  to `Frame`/`FrameMut`/`FrameBuffer`, resolved at capture (ezk-image/OBS model, minus
  "unknown"), and require the transport to declare the same in its stream format.
  Rejecting "unknown" at the type level keeps the guess in one place (the backend).

---

## 2. BGRA versus RGBA, and UYVY

### What cameras deliver

- macOS: Chromium's default capture format is `'420v'` (NV12, video range)
  ([CR] `video_capture_device_avfoundation.mm:71-72`); it maps `'420f'` (behind a
  feature flag), `'420v'`, `'2vuy'` (UYVY), `'yuvs'` (YUY2) and `'dmb1'` (MJPEG)
  (`:285-307`). Core Video defines `'2vuy'` as "Cb Y'0 Cr Y'1" (UYVY) and `'yuvs'` as
  "Y'0 Cb Y'1 Cr" (YUY2) ([SDK] `CVPixelBuffer.h:66`, `:85`).
- Windows (Media Foundation): Chromium accepts I420, YUY2, UYVY, RGB24, RGB32, ARGB32,
  MJPG, NV12, YV12 ([CR] `media/capture/video/win/video_capture_device_mf_win.cc:340-348`).
- Linux (V4L2): Chromium accepts YUV420, NV12, Y16/Z16/INVZ, YUYV, RGB24, MJPEG, JPEG —
  **no UYVY, no 32-bit RGB** ([CR] `v4l2_capture_delegate.cc:82-99`). Upstream
  libwebrtc's V4L2 capturer (which Firefox vendors; Firefox's own copy was not checked)
  accepts a wider list, including UYVY, NV12, ABGR32/ARGB32/RGBA32/BGR32/RGB32
  ([WRTC] `modules/video_capture/linux/video_capture_v4l2.cc:154-172`).

### What virtual cameras offer, per system

- **OBS macOS**: extension advertises BGRA 1920x1080 (above); the host sends whatever
  OBS's output format is if Core Video supports it, else converts to NV12
  ([OBS] `plugin-main.mm:337-354`, mapping `:229-239` includes UYVY `'2vuy'`).
- **OBS Windows** (DirectShow filter): offers NV12, I420, YUY2 at OBS's size
  ([OBS] `plugins/win-dshow/virtualcam-module/virtualcam-filter.cpp:86-90`); the shared
  memory carries NV12 (`shared/obs-shared-memory-queue/shared-memory-queue.c:45`,
  `:168-169`).
- **OBS Linux**: writes `V4L2_PIX_FMT_YUYV` to v4l2loopback
  ([OBS] `plugins/linux-v4l2/v4l2-output.c:187-205`).
- **akvirtualcamera**: macOS ARGB32, RGB24, RGB565/555, UYVY, YUY2
  ([AKVC] `cmio/PlatformUtils/src/utils.cpp:66-71`); Windows MF RGB32 (mapped to its
  `PixelFormat_bgrx`), RGB24, RGB565/555, UYVY, YUY2, NV12
  (`windows/mf/MFUtils/src/utils.cpp:51-57`). Note the mapping: MF `RGB32` is **B,G,R,X
  in memory**.
- **v4l2loopback** itself accepts many formats including BGR32, RGB32, ABGR32, YUYV,
  UYVY ([V4L2LB] `v4l2loopback_formats.h:15-125`); what matters is the reader (Chrome:
  list above).

### What the detector wants

- OpenCV's YuNet wrapper builds the blob with `dnn::blobFromImage(pad_image)`
  ([OCV] `modules/objdetect/src/face_detect.cpp:141`, `:147`), whose `swapRB` defaults to
  `false` (`modules/dnn/include/opencv2/dnn/dnn.hpp:1148-1150`): the model is fed the Mat
  as is, and OpenCV's convention is BGR. Garim's model card records that upstream does
  not state the colour order (`models/yunet/MODEL_CARD.md:88-90`); OpenCV's own wrapper
  is the strongest evidence for BGR. Not found: an upstream statement of YuNet's channel
  order (searched the opencv_zoo README/demo via the model card, and `face_detect.cpp`).
- MediaPipe (phase 4) takes RGB; not researched further here.

### Conclusion (Proposal)

- **BGRA** as the one post-trait format. Precedents: the macOS sink is BGRA (ADR-0011,
  OBS extension); MF `RGB32` is BGRX in memory (akvirtualcamera's mapping); YuNet via
  OpenCV is BGR, so dropping the A byte at the inference resize needs no swap; the
  `yuv` crate writes BGRA directly from NV12/YUYV/UYVY (`yuv_nv12_to_bgra`,
  `yuyv422_to_bgra`, `uyvy422_to_bgra`, [YUV] `src/lib.rs:188`, `:378`, `:386`). RGBA has
  no sink and no detector in phase 1 asking for it.
- **Windows and Linux outputs cannot be BGRA for every reader**: Chrome on Linux reads no
  32-bit RGB from V4L2 ([CR] `v4l2_capture_delegate.cc:82-99`), and OBS's DirectShow
  filter offers only YUV. So B2/B3 convert BGRA → YUY2/NV12 inside the transport; that
  conversion then owns the output matrix/range choice (V4L2 docs: sRGB → BT.601 limited;
  Chromium labels its own RGB→I420 conversions REC601 limited,
  `video_capture_device_client.cc:104-144`). Core needs no output colour field for this.
- **UYVY**: do not add it to core. It is a native camera format on macOS and Windows,
  handled inside the backend by `uyvy422_to_bgra`. Whether A6 *accepts* `'2vuy'` natively
  is A6's call; it does not touch the frozen types if (a) above is chosen.

---

## 3. The clock for capture timestamps and queue age

### Does `std::time::Instant` count sleep?

- Fact: the docs say it is "not specified whether system suspends count as elapsed time
  or not. The behavior varies across platforms and Rust versions" ([RUST]
  `library/std/src/time.rs:56-57`). The platform table: UNIX `CLOCK_MONOTONIC`, Darwin
  `CLOCK_UPTIME_RAW`, Windows `QueryPerformanceCounter` (`time.rs:111-119`); the code
  agrees (`library/std/src/sys/time/unix.rs:55-70`; `sys/time/windows.rs:31-37`).
- macOS: `CLOCK_UPTIME_RAW` "does not increment while the system is asleep"; by
  contrast `CLOCK_MONOTONIC` "will continue to increment while the system is asleep"
  (`man clock_gettime`, macOS 26.6). → `Instant` **does not count sleep on macOS**.
- Linux: `CLOCK_MONOTONIC` "does not count time that the system is suspended";
  `CLOCK_BOOTTIME` "also includes any time that the system is suspended"
  (<https://man7.org/linux/man-pages/man2/clock_gettime.2.html>). → **does not count
  suspend on Linux**.
- Windows: QPC returns ticks "including the time when the machine was in a sleep state
  such as standby, hibernate, or connected standby"
  (<https://learn.microsoft.com/en-us/windows/win32/sysinfo/acquiring-high-resolution-time-stamps>).
  → **counts sleep on Windows**. (`QueryUnbiasedInterruptTime` is the one that excludes
  it, <https://learn.microsoft.com/en-us/windows/win32/api/realtimeapiset/nf-realtimeapiset-queryunbiasedinterrupttime>.)
- History: rust-lang/rust#87906 (open) reports shortened durations across suspend;
  PR #88714 ("use CLOCK_BOOTTIME in Instant::now") was closed unmerged on 2022-12-15
  after the libs team found "no consensus", one point being that futex/condvar APIs
  support only `CLOCK_REALTIME`/`CLOCK_MONOTONIC` (comment by m-ou-se, 2022-12-14, on
  #88714).

### What other projects use

| Project | Clock | Counts sleep? | Source |
| --- | --- | --- | --- |
| Chromium `TimeTicks` | mac `mach_absolute_time`; Linux `CLOCK_MONOTONIC`; Win QPC if non-stop TSC else `timeGetTime` | doc: "may 'stand still' (e.g., if the computer is suspended)"; separate `LiveTicks` (never counts suspend) and internal `RealTicks` (always counts, `mach_continuous_time`) | [CR] `base/time/time.h:16-22`, `:1333-1371`; `time_apple.mm:108-124`; `time_now_posix.cc:100-101`; `time_win.cc:520-541` |
| libwebrtc `VideoFrame::timestamp_us` | "System monotonic clock, same timebase as TimeMicros()": mac `mach_absolute_time`, POSIX `CLOCK_MONOTONIC`, Win `timeGetTime` | no on mac/Linux | [WRTC] `api/video/video_frame.h:198-199`; `rtc_base/system_time.cc:46-80` |
| OBS `os_gettime_ns` | mac `CLOCK_UPTIME_RAW`; Linux `CLOCK_MONOTONIC`; Win QPC | no on mac/Linux, yes on Win | [OBS] `libobs/util/platform-cocoa.m:41-44`; `platform-nix.c:220-225`; `platform-windows.c:391-396` |
| Core Media host time clock | `mach_absolute_time` | no (same clock as `CLOCK_UPTIME_RAW`) | [SDK] `CoreMedia.framework/Headers/CMSync.h:41-42`, `:144-151` |
| V4L2 buffer timestamps | `V4L2_BUF_FLAG_TIMESTAMP_MONOTONIC` = `CLOCK_MONOTONIC` | no | <https://docs.kernel.org/userspace-api/media/v4l/buffer.html> |
| Garim extension staleness clock | `clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW)` | yes (macOS man page: "like CLOCK_MONOTONIC") | `platform/macos/CameraExtension/StreamSource.swift:65-66` |
| quanta | Unix `CLOCK_MONOTONIC` (also on macOS, where it counts sleep), Win QPC | macOS yes, Linux no, Win yes | [QUANTA] `src/clocks/monotonic/unix.rs:11`; `windows.rs:14` |

**Where they disagree:** every media stack's frame clock (Chromium, libwebrtc, OBS, Core
Media, V4L2) stops during sleep on macOS/Linux; ADR-0011's queue-age rule wants one that
counts sleep, which Chromium has only as a separate type (`RealTicks`/`mach_continuous_time`).

### Testable time types

- `tokio::time::Instant` wraps `std::time::Instant` and is advanced by `time::pause()`
  / `time::advance()` in tests ([TOKIO] `tokio/src/time/instant.rs:25-35`;
  `tokio/src/time/clock.rs:161`) — a global, runtime-bound mock.
- `quanta::Instant(pub(crate) u64)` is a newtype over raw nanoseconds; `Clock::mock()`
  returns a clock and an `Arc<Mock>` that tests `increment` ([QUANTA]
  `src/instant.rs:29`; `src/lib.rs:355-375`; `src/mock.rs:39-51`).
- libwebrtc's frame time is a plain `int64_t` microsecond count on a named clock
  ([WRTC] `video_frame.h:198-199`).
- `web-time` was not read (not needed: it targets wasm).

### Conclusion (Proposal)

- Core holds **`CaptureTime(Duration)`**: a `Copy` newtype, "time since an arbitrary
  process-wide origin on Garim's capture clock", comparable and subtractable, with no
  `now()` in `garim-core` (time is passed in; quanta/libwebrtc shape, not tokio's global
  mock). Policy tests build values with `CaptureTime::from_duration`.
- The one `now()` lives in `garim-capture` (per-system backend, where `cfg(target_os)` is
  allowed): `mach_continuous_time` on macOS, `CLOCK_BOOTTIME` on Linux, QPC on Windows,
  so that "age" counts sleep everywhere, as ADR-0011 requires of the extension. The
  backend converts the device timestamp (host clock / `CLOCK_MONOTONIC`) only if it
  needs it; otherwise it stamps at arrival. The primary guard across sleep stays the new
  `CaptureGeneration` on wake (`core/frame.rs:266-270`), so the clock choice is a second
  line, not the only one.
- `compose` bounds plan age with `CaptureTime` differences (replacing `MAX_PLAN_AGE`'s
  frame count, issue #10).

---

## 4. Handing pooled frames between threads without allocation

### Patterns

- **OBS async frame cache**: frames have an atomic `refs`; a `used` flag marks a cache
  slot in use; `cache_video` reuses an unused slot, else allocates and grows the cache
  ([OBS] `libobs/obs-source.c:3556-3611`; decref `:745-749`); idle slots are freed after 5
  ticks (`:3537-3552`). Slow consumer: at 30 queued frames it frees the cache and **drops
  the new frame** (`:3554-3567`).
- **OBS virtual-camera shared memory** (Windows): three fixed slots; the writer writes
  slot `++write_idx % 3`, then publishes `read_idx = inc`; the reader copies slot
  `read_idx % 3` — **latest wins** ([OBS] `shared-memory-queue.c:157-173`, `:194-218`).
  There is no sequence check after the read, so a writer that laps the reader by three
  frames could overwrite the slot being read (by reading the code; not measured).
- **Chromium capture buffer pool**: a fixed `count_` of trackers; a buffer is reusable
  only when `!IsHeldByProducerOrConsumer()`; consumers add holds
  (`HoldForConsumers`/`RelinquishConsumerHold`); when all are held, reservation fails with
  `kMaxBufferCountExceeded` ([CR] `media/capture/video/video_capture_buffer_pool_impl.cc:214-235`,
  `:254-300`) and the frame is **dropped** with
  `VideoCaptureFrameDropReason::kBufferPoolMaxBufferCountExceeded`
  (`video_capture_device_client.cc:422-425`; mojom `:292`).
- **Chromium `media::VideoFramePool`**: memory returns to the pool when the wrapping
  `VideoFrame` is destroyed (destruction observer) ([CR] `media/base/video_frame_pool.h:19-26`;
  `video_frame_pool.cc:118-135`).
- **libwebrtc `VideoFrameBufferPool`**: a buffer is reused only if `HasOneRef()` (only the
  pool holds it); at `max_number_of_buffers` it **returns null** ([WRTC]
  `common_video/include/video_frame_buffer_pool.h:27-50`; `video_frame_buffer_pool.cc:100`,
  `:139-140`, `:352`).
- **GStreamer `GstBufferPool`**: at `max_buffers`, `acquire` **blocks** until a release
  or flush, or returns at once with `GST_BUFFER_POOL_ACQUIRE_FLAG_DONTWAIT` ([GST]
  `subprojects/gstreamer/gst/gstbufferpool.c:1147-1160`). Its `queue` element chooses
  the drop side: "Leaky on upstream (new buffers)" or "Leaky on downstream (old
  buffers)" (`plugins/elements/gstqueue.c:254-255`).
- **`triple_buffer`**: writer never blocks, latest wins; `publish()` swaps and reports
  whether an unread value was overwritten; the input buffer after a publish holds
  "totally unrelated contents" ([TB] `src/lib.rs:300-375`).
- **`ringbuf`**: `try_push` returns `Err(item)` when full — drop newest
  ([RB] `src/traits/producer.rs:36-50`).
- **`arc-swap`**: an `RwLock<Arc<T>>` replacement for read-mostly data ([arc-swap]
  `src/lib.rs:13`); storing a new value means a new `Arc`, i.e. an allocation per frame
  unless `Arc`s are recycled.

**Where they disagree:** on a slow consumer, Chromium, libwebrtc, OBS's async path and
ringbuf drop the **newest** frame (producer cannot get a buffer); OBS's virtual-camera
ring, triple_buffer and GStreamer's `leaky=downstream` keep the **newest** and drop the
oldest; GStreamer's pool can also **block** the producer. All prevent reuse of a buffer
in flight by a hold count (OBS `refs`, Chromium holds, libwebrtc `HasOneRef`, GStreamer
release-on-unref).

### Conclusion (Proposal)

- A fixed pool, sized at open (3 or 4 BGRA buffers at the output size), of
  reference-counted slots preallocated once: libwebrtc's rule "reusable only when the
  pool holds the only reference", which Rust expresses as `Arc::get_mut`/`strong_count`
  on a pooled `Arc<FrameSlot>` with no allocation after open. Inference and output may
  both hold the same slot (shared read), which the gap analysis needs (2.3).
- Slow consumer: **latest wins** on the capture→inference hop (a mailbox of one: the
  capture thread replaces an unconsumed slot, as OBS's ring and triple_buffer do), because
  a stale picture is worse than a skipped one for a live camera and because the pool
  cannot starve while the hand-off holds at most one waiting slot. If every slot is held,
  the capture thread drops the new frame (Chromium/libwebrtc) and counts it; that is
  never a privacy issue because nothing uncovered leaves the output thread.
- Core's share is small: `FrameBuffer` (or a capture-owned slot type) must be `Send`
  and carry its `FrameStamp` + `CaptureTime`; the pool type itself can be A6's. To verify
  in A6 with the allocation harness: whether the chosen channel (`std::sync::mpsc::sync_channel`
  or a single-slot mailbox) allocates per send — not checked here.

---

## 5. A capture error vocabulary

### W3C getUserMedia ([GUM], `getUserMedia()` algorithm and `MediaStreamTrack` events)

- `NotAllowedError`: the "Permission Failure" step (user or UA denied).
- `NotFoundError`: no device of the requested kind.
- `NotReadableError`: "a hardware error such as an OS/program/webpage lock prevents
  access", and also when a device chosen earlier is "no longer suitable" after approval.
- `OverconstrainedError`: no device satisfies the required constraints.
- `AbortError`: "device access fails for any reason other than those listed above".
- After start: `mute` = "temporarily unable to provide data"; `ended` = "will no longer
  provide any data, either because the user revoked the permissions, or because the
  source device has been ejected".

### Chromium

- `VideoCaptureError` has **150** values, almost all platform-specific (prefix counts:
  Win 30, ChromeOS 30, Android 14, Mac 12, ...), e.g.
  `kVideoCaptureManagerDeviceConnectionLost`, `kWinMediaFoundationSystemPermissionDenied`,
  `kWinMediaFoundationCameraBusy`, `kMacAvFoundationReceivedAVCaptureSessionRuntimeErrorNotification`
  ([CR] `media/capture/mojom/video_capture_types.mojom:124-276`, lines 128, 235, 249, 271).
  `VideoCaptureFrameDropReason` has **34** values (`:277-...`), grouped by producer
  (device client, V4L2, Android, DirectShow, MF, buffer pool, resolution adapter).
- Blink maps request results to DOM errors: `PERMISSION_DENIED`, `..._BY_SYSTEM`,
  `..._BY_USER` → `NotAllowedError`; `NO_HARDWARE` → `NotFoundError`; `DEVICE_IN_USE`,
  `DEVICE_REMOVED`, `TRACK_START_FAILURE_VIDEO` → `NotReadableError`;
  `START_VIDEO_SOURCE_TIMEOUT` and shutdowns → `AbortError`; `CONSTRAINT_NOT_SATISFIED`
  → `OverconstrainedError` ([CR] `third_party/blink/renderer/modules/mediastream/user_media_request.cc:880-958`).
  Note: busy and removed share one DOM error.
- MF "busy" is inferred: on `MF_E_HW_MFT_FAILED_START_STREAMING` Chromium asks the
  activity monitor whether another process uses the camera and reports `CameraBusy`
  only if so (`video_capture_device_mf_win.cc:2617-2630`, `:2800-2818`).

### Platform errors

- AVFoundation: `AVErrorDeviceWasDisconnected = -11808`, `AVErrorDeviceNotConnected =
  -11814`, `AVErrorDeviceInUseByAnotherApplication = -11815`,
  `AVErrorDeviceAlreadyUsedByAnotherSession = -11804`, `AVErrorApplicationIsNotAuthorized
  = -11836`, `AVErrorMediaServicesWereReset = -11819` ([SDK] `AVFoundation.framework/Headers/AVError.h:36-70`);
  permission `AVAuthorizationStatus { NotDetermined, Restricted, Denied, Authorized }`
  (`AVCaptureDevice.h:2148-2151`); `AVCaptureDeviceWasDisconnectedNotification`
  (`AVCaptureDevice.h:41`).
- Media Foundation: `MEVideoCaptureDeviceRemoved` "indicate[s] that the device has been
  removed" (<https://github.com/MicrosoftDocs/win32/blob/docs/desktop-src/medfound/mevideocapturedeviceremoved.md>);
  permission and busy as in Chromium above. Not found: a Microsoft page that names the
  HRESULT for "camera privacy setting off" (searched the MF error-code page source, which
  fetched empty, and Chromium's MF file, which does not show where
  `kWinMediaFoundationSystemPermissionDenied` is raised).
- V4L2: `-ENODEV`/`-EIO` on unplug (recorded in Garim's own research note,
  `research_notes/.../exceptional_situations_session.md:58`, `:76`; not re-verified here).

### Conclusion (Proposal)

A `garim-capture` `thiserror` enum the app can match, five kinds, each with the caller's
decision, aligned with the W3C names:

| Kind | W3C analogue | Caller does | UI (ui-spec) |
| --- | --- | --- | --- |
| `PermissionDenied` (incl. not yet granted) | `NotAllowedError` | wait for the user (permission change / app focus), no retry loop | "permission off" |
| `DeviceNotFound` (none, or gone) | `NotFoundError`, track `ended` | wait for the device list to change | "busy or unplugged" |
| `DeviceBusy` | `NotReadableError` | retry with backoff | "busy or unplugged" |
| `FormatNotOffered` | `OverconstrainedError` | give up for this device (pick another) | generic |
| `Timeout` / `Backend` | `AbortError`, track `mute` | retry, then restart the backend | generic |

Every kind is the neutral frame (`Stage::Capture`). In core only `Recovery` changes:
`Retry`, `Restart`, `WaitForUser`, `WaitForDevice`, `Fatal` (W3C's split of
"temporarily" vs "no longer" plus Chromium's permission/hardware split). Chromium's
150-value enum is the counter-example: platform-specific values are for logs, not for
the caller's decision, so they stay inside the backend (as `tracing` fields).

---

## 6. Camera size versus output size

- **OBS macOS**: libobs scales the canvas to the output size before the host sees it
  (`obs_output_set_video_conversion`, [OBS] `plugin-main.mm:339-354`); the host then sends
  buffers at OBS's output size while the extension advertises a fixed 1920x1080, and the
  extension forwards the sample as is, unchecked (`OBSCameraDeviceSource.swift:52-60`,
  `:242-271`). Scaling owner: host.
- **OBS Windows**: the DirectShow filter renegotiates only when OBS itself is the reader
  (`in_obs`); otherwise it keeps the negotiated format and **stretches** with a
  nearest-neighbour scaler, per axis, no aspect correction ([OBS]
  `virtualcam-filter.cpp:245-260`; `plugins/win-dshow/tiny-nv12-scale.c:20-50`, where
  `src_x = x * src_cx / dst_cx` and `src_line = y * src_cy / dst_cy` independently).
  Scaling owner: driver.
- **OBS Linux**: v4l2loopback at OBS's output size, conversion by libobs
  (`v4l2-output.c:187-205`). Owner: host.
- **akvirtualcamera**: the driver converts to the negotiated format with a user setting
  "Aspect Ratio" = Ignore (default 0, stretch), Keep, Expanding (crop to fill); the
  converter also has `Fit`, which letterboxes on black ([AKVC]
  `cmio/VCamIPC/src/ipcbridge.cpp:796-808`; `VCamUtils/src/ipcbridge.h:47-58` for the
  default field; `VCamUtils/src/videoconverter.h:40-45`; `videoconverter.cpp:8675-8720`,
  `:8839-8840`). Owner: driver.
- **Chromium / W3C**: `resizeMode: "crop-and-scale"` = "downscaled and/or cropped ...
  The media MUST NOT be upscaled, stretched or have fake data created" ([GUM],
  `VideoResizeModeEnum`). Chromium crops the largest centred rectangle of the target
  aspect, then scales (`ComputeLetterboxRect`, [CR]
  `third_party/blink/renderer/modules/mediastream/video_track_adapter.cc:101-125`,
  `:575-592`) — crop to fill, owner: the browser, not the camera.
- **Zoom / Snap Camera**: closed source; no primary source found. Searched Zoom support
  and community for "original ratio"/"HD" handling; only user forum threads were found,
  which report that Zoom's own "Original ratio"/"HD" settings decide 4:3 vs 16:9 on
  Zoom's side (<https://community.zoom.com/t5/Meetings/Cannot-enable-Original-Ratio-under-video-settings/m-p/9060>;
  not authoritative).
- **Changing the advertised format while read**:
  - macOS: "formats should not change during the life cycle of the associated stream"
    ([SDK] `CoreMediaIO.framework/Headers/CMIOExtensionStream.h:193-199`).
  - v4l2loopback: while other openers own the device, `TRY_FMT` returns the existing
    format and `S_FMT` returns `-EBUSY` with buffers allocated ([V4L2LB]
    `v4l2loopback.c:1117-1119`, `:1145-1156`).
  - DirectShow (OBS): changes only for OBS as reader; others get scaling (above).

**Where they disagree:** stretch (OBS Windows, akvirtualcamera default), crop to fill
(Chromium, spec; akvirtualcamera "Expanding"), letterbox (akvirtualcamera "Fit"). Who
scales: host (OBS mac/Linux) or driver (OBS Windows, akvirtualcamera). Nobody
renegotiates under a foreign reader.

### Conclusion (Proposal)

- Output size is fixed per transport for the life of a stream (1280x720 on macOS,
  ADR-0011); never renegotiate.
- The **capture backend** scales once, in the same pass as the colour conversion, into
  the pool buffer at the output size, **cropping to fill, centred** (Chromium/W3C: no
  stretch); upscaling a 640x480 camera is allowed because Garim is the camera, not a UA
  constrained by `resizeMode`. Then every frame after the trait already has the output
  size, `compose`'s `SizeMismatch` refusal stays as a safety net, and detection runs on
  exactly the pixels that will be sent (cropped-away pixels are never sent).
- Open, for A6: the `yuv` crate's resampling capability was not checked; if it has none,
  a scaler is a dependency decision (ezk-image has `src/resize.rs`), possibly an ADR.
  Letterbox vs crop could later become a user setting (akvirtualcamera precedent) without
  touching core types.

---

## 7. Binding a published frame to its slot

- **iceoryx2** (typestate loan): `publisher.loan_uninit()` → `SampleMutUninit`;
  `write_payload(value)` (or `unsafe assume_init`) → `SampleMut`; `sample.send(self)`
  consumes it; a `SampleMut` that is not sent "will release the loaned memory when going
  out of scope" ([ICE] `iceoryx2/src/sample_mut_uninit.rs:20-35`, `:429`, `:466`;
  `sample_mut.rs:84-90`, `:326-329`; `port/publisher.rs:744`, `:780`). Uninitialised
  memory cannot be sent without an explicit `unsafe`; dropped = discarded.
- **wgpu `QueueWriteBufferView`**: a "write-only view into a staging buffer"; reading it
  "will not yield the current contents"; **dropping it schedules the copy** (commit on
  drop) ([WGPU] `wgpu/src/api/queue.rs:67-75`, `:96-105`, `:190-205`).
- **triple_buffer**: two forms: `input_buffer_mut()` + explicit `publish()`, or an RAII
  `input_buffer_publisher()` that publishes on drop; the input buffer may hold unrelated
  old contents ([TB] `src/lib.rs:300-375`).
- **ringbuf**: `vacant_slices_mut()` hands out `MaybeUninit` memory; the caller must
  follow with `unsafe advance_write_index(n)`; in `push_iter`, "If the iterator panics,
  the initialized prefix is published during unwinding" ([RB]
  `src/traits/producer.rs:19-35`, `:58-66`).
- **OBS shared memory**: write the slot, then publish the index; readers see only
  published indices ([OBS] `shared-memory-queue.c:159-173`). No per-slot sequence check
  on read.
- **IOSurface**: `IOSurfaceLock`/`Unlock` bound CPU access; unlocking after a write
  increments a modification seed; `IOSurfaceGetSeed` tells a reader whether contents
  changed ([SDK] `IOSurface.framework/Headers/IOSurfaceRef.h:186-208`, `:239-241`).
- **DXGI swap chains**: with `DISCARD`/`FLIP_DISCARD`, back-buffer contents are
  discarded after `Present` (<https://github.com/MicrosoftDocs/sdk-api/blob/docs/sdk-api-src/content/dxgi/ne-dxgi-dxgi_swap_effect.md>
  lines 56, 93) — the API makes "what was there before" undefined rather than trusting it.

**Where they disagree:** commit-on-drop (wgpu, triple_buffer's guard, ringbuf on unwind)
versus explicit consuming publish with drop = discard (iceoryx2, triple_buffer's
`publish()`). Initialisation is proven by typestate (iceoryx2), by `unsafe` contract
(ringbuf), or not at all (OBS, triple_buffer: stale contents are expected).

### Conclusion (Proposal)

- iceoryx2's shape, without its `unsafe` escape: the transport lends a slot
  (`OutputSlot`, a `FrameMut` plus a private `SlotToken { transport, index, lease }`);
  `compose` **consumes** the slot and returns an `OutputFrame` that owns that token;
  `transport.publish(frame: OutputFrame)` checks the token is its outstanding lease and
  consumes it. Dropping an `OutputSlot` or `OutputFrame` without `publish` discards it;
  **no publish on drop** (rejecting wgpu/ringbuf: a panic mid-cover would otherwise
  publish a half-written slot).
- Initialisation is already proven by construction: `compose` neutral-fills every byte
  before the cover (`core/output.rs:153-190`), so the "uninit" typestate is the
  `OutputSlot` and the "init" one is `OutputFrame`; no `assume_init` exists.
- This closes R1 in the gap analysis (an `OutputFrame` from another buffer cannot be
  published: wrong or missing token) with a runtime check of two integers, and needs no
  core trait (core defines `SlotToken`, `OutputSlot::new` for transports, and the
  consuming `compose`). A branded-lifetime variant (GhostCell-style) was not researched
  and would be heavier to use across three platform crates.

---

## Summary table

| Q | Options | Precedents for each | Proposal (mine) |
| --- | --- | --- | --- |
| 1 Colour metadata | (a) metadata-free frames, matrix/range as conversion arguments; (b) range+matrix on every frame | (a) `yuv` crate; (b) OBS, Chromium, libwebrtc, GStreamer, FFmpeg, ezk-image, dcv | (a): BGRA after the trait, no colour field in core; backend resolves matrix/range from the device, defaults to limited range and the source system's documented matrix (Apple/MF 709, V4L2 601); `Bgra8` documented as full-range sRGB, sink stream declared without extensions (OBS). If YUV ever crosses: `ColorRange{Limited,Full}` + `ColorMatrix{Bt601,Bt709}`, no `Unknown` |
| 2 Working format; UYVY | BGRA; RGBA; carry YUV | BGRA: macOS sink, MF RGB32=BGRX (akvirtualcamera), OpenCV/YuNet BGR, `yuv` writes BGRA; YUV out: OBS dshow/v4l2, Chrome-Linux readers | BGRA only after the trait; UYVY handled inside the backend, not in core; Windows/Linux transports convert BGRA→YUY2/NV12 |
| 3 Clock | `std::Instant`; sleep-counting clock; newtype over `Duration` | Instant stops in sleep on mac/Linux (Rust docs, man pages), counts on Windows (MS); Chromium/libwebrtc/OBS/Core Media all stop; testable newtypes: quanta, libwebrtc int64; tokio global mock | `CaptureTime(Duration)` in core, no `now()` in core; capture backend's clock counts sleep (`mach_continuous_time`/`CLOCK_BOOTTIME`/QPC); wake still bumps the generation |
| 4 Pool hand-off | drop newest; drop oldest (latest wins); block | newest: Chromium, libwebrtc, OBS async, ringbuf; oldest: OBS vcam ring, triple_buffer, GStreamer leaky downstream; block: GstBufferPool | fixed preallocated pool of refcounted slots (reuse when only the pool holds it, libwebrtc), single-slot latest-wins mailbox to inference, drop new frame if all held |
| 5 Error vocabulary | big platform enum; small decision enum | Chromium 150-value enum (logs) vs W3C five names + mute/ended | five kinds in `garim-capture` (`PermissionDenied`, `DeviceNotFound`, `DeviceBusy`, `FormatNotOffered`, `Timeout/Backend`); core `Recovery` gains `WaitForUser`, `WaitForDevice` |
| 6 Size/aspect | stretch; crop-to-fill; letterbox; renegotiate | stretch: OBS dshow, akvirtualcamera default; crop: Chromium, W3C ("MUST NOT be ... stretched"); letterbox: akvirtualcamera Fit; renegotiation forbidden by CMIO header and v4l2loopback while read | fixed output size; capture backend converts and scales once, centred crop-to-fill, into the pool buffer; keep `SizeMismatch` as a safety refusal |
| 7 Slot binding | commit on drop; explicit consuming publish; index-only | drop-commit: wgpu, triple_buffer guard, ringbuf unwind; consuming send: iceoryx2, triple_buffer `publish`; index: OBS | `OutputSlot` (lent with a `SlotToken`) consumed by `compose`; `OutputFrame` owns the token; `publish(OutputFrame)` checks it; drop discards, never publishes |
