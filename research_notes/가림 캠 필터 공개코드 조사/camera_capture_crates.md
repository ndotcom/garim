# Rust camera capture crates against Garim's needs (2026-11-30)

Scope: after spike S3 found that `nokhwa` 0.10.11 cannot open a USB UVC
webcam at a useful size on macOS (roadmap section 9), the alternatives on
crates.io were read at source level for the same points. Figures are from
the crates.io API on 2026-11-30; code references are to the commit given.

Needs: one camera at about 1280x720 and 30 fps; the newest frame without a
per-frame copy where possible; a timeout rather than blocking forever; the
native pixel format reported as it is; formats listed without
reconfiguring the device; release within a second of stopping; no panic or
abort on a device that offers one size in several pixel formats.

## Candidates that could be measured

- `cameras` 0.3.2 (2026-05-16, MIT OR Apache-2.0; macOS on
  `objc2-av-foundation`, Windows Media Foundation, Linux `v4l`). Picks the
  first format of the right size whose own rate ranges contain the
  requested rate and takes the frame duration from that same format, with
  the Objective-C exception caught
  (`matthewjberger/cameras@64ade44809ba`, `crates/cameras/src/macos/session.rs`
  L84-119, L149-190). Forces BGRA output (L206-211) and maps unknown
  four-character codes to BGRA in its listing (`enumerate.rs` L65-74);
  copies every frame (`delegate.rs` L70-74); a bounded queue of 3 that
  drops the newest frame; `recv_timeout` exists (`camera.rs` L46); listing
  does not lock the device. Used only by its own UI crates.
- `shiguredo_video_device` 2026.4.0 (2026-11-05, Apache-2.0; AVFoundation,
  V4L2, PipeWire, Media Foundation; Objective-C built by `build.rs`).
  Picks the closest format by size only, then clamps the rate to that
  format's ranges, so it cannot throw but can settle on a low-rate twin
  (`shiguredo/video-device-rs@eb14813b723e`, `src/video_avf.m` L414-466).
  Passes planes straight from a retained `CVPixelBuffer` (L47-58); callback
  only, no queue or timeout; the permission request waits forever
  (L333-340).
- `ccap-rs` 1.6.0 (2026-03-21, MIT; bindings over a vendored C++ library:
  AVFoundation, DirectShow and Media Foundation, V4L2). Chooses the format
  and its rate range as a pair (`wysaid/CameraCapture@d1876005be7e`,
  `src/ccap_imp_apple.mm` L531-571, L630-638); frames point at the
  `CVPixelBuffer` planes (L890-924); `grab_frame(timeout_ms)`. Brings a
  C++ build; no reverse dependencies.

## Ruled out

- `nokhwa` 0.11 is not on crates.io; on its development branch `set_all`
  still pairs the last same-size format with another format's rate range
  (`l1npengtul/nokhwa@0ceddb5a8526`, `nokhwa-bindings-macos/src/lib.rs`
  L974-1035) and still copies every frame (L421-426).
- `media-device` 0.9.1: the matched frame rate is updated across all
  formats, the same class of mismatch
  (`rust-media/media-rs@5ba1a2622da9`, `media-device/src/mac/av_foundation.rs`
  L336-382).
- `kamera` 0.0.2 (2023): default device only, no format selection.
  `eye-hal` 0.2.0, `rscam` 0.5.5, `v4l` 0.14.0, `linuxvideo` 0.3.5: no
  macOS backend (`v4l` or `linuxvideo` could serve Linux).
- Cap's camera crates are not on crates.io and need a git fork of `cidre`
  (`CapSoftware/Cap@5a1b9c73a5b6`, `Cargo.toml` L56). `crabgrab`, `scap`:
  screens only. `crabcamera`: a wrapper over nokhwa 0.10. `avcapture`
  0.7.2: macOS only through a Swift bridge, no dependents.

## Writing it directly

`objc2-av-foundation` 0.3.2 (2025-10-04, Zlib OR Apache-2.0 OR MIT, 3.3
million downloads) exposes `AVCaptureSession`, `AVCaptureDevice`,
`AVCaptureVideoDataOutput` and their inputs. `cameras` builds a complete
macOS capture path on it, which shows the bindings are sufficient and
serves as a reference for the calls.

## Judgement

Each candidate misses at least one need (native format, a newest-frame
slot, or a timeout), and closing the gap means wrapping or forking it.
Direct capture on the bindings can pair size, pixel format and rate from
one format, catch the configuration exception, hand out a retained
`CVPixelBuffer` without a copy, keep one newest frame with a timeout, and
report the native four-character code.
