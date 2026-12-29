# Architecture Decision Records

Format: [MADR 4](https://adr.github.io/madr/) (template `MIT OR CC0-1.0`),
one file per decision, numbered `NNNN-kebab-title.md`. Create new ones with
the `/adr` skill.

| ADR | Title | Status |
| --- | --- | --- |
| [0001](0001-license-gpl3.md) | License Garim under GPL-3.0-or-later | accepted |
| [0002](0002-polyglot-drivers.md) | Rust core with native Swift (CMIO) and C++ (DirectShow) drivers | accepted |
| [0003](0003-direct-distribution.md) | Distribute directly via GitHub Releases, not app stores | accepted |
| [0004](0004-face-lost-behaviour-is-a-user-setting.md) | Face-lost behaviour is a user setting; appearance tool, not anonymity tool | accepted |
| [0005](0005-seed-design-and-pretendard.md) | Build the UI on SEED Design tokens with Pretendard and an orange accent | accepted |
| [0006](0006-bundle-yunet-as-the-default-detector.md) | Bundle YuNet as the default face detector; defer the MediaPipe-only build | accepted |
| [0007](0007-dependencies-and-onnx-runtime-provisioning.md) | Dependency set for phases 0 to 2, a fetch script for ONNX Runtime, and instruction counts with gungraun | accepted |
| [0008](0008-garim-capture-with-nokhwa-behind-a-trait.md) | A `garim-capture` crate using nokhwa behind a trait, proven by a capture spike | accepted |
| [0009](0009-windows-filter-binaries-and-macos-architecture.md) | Windows filter for x86, x64 and Arm64X; Apple Silicon only on macOS | accepted |
| [0010](0010-no-ip-networking-local-ipc-allowed.md) | "No network" means no IP networking; local IPC is allowed in named forms | accepted |
| [0011](0011-macos-transport-cmio-sink-stream.md) | macOS transport: the host feeds the camera extension through its Core Media I/O sink stream | accepted |
| [0012](0012-virtual-camera-lifecycle-behaviour.md) | Garim Camera is always listed; the host starts when the camera is read and quits when it is not | accepted |
| [0013](0013-macos-capture-on-avfoundation-bindings.md) | macOS capture is Garim's own code on the AVFoundation bindings, not nokhwa | accepted |
| [0014](0014-fuzzing-on-the-stable-toolchain.md) | Fuzz targets live in their own workspace and run on the stable toolchain | accepted |
| [0015](0015-cover-artwork-and-the-mask-before-the-mesh.md) | Garim draws its mask, takes its emoji from Noto, and places both from the face box until the mesh exists | accepted |
| [0016](0016-own-capture-on-windows-and-linux-and-the-mjpeg-decoder.md) | Capture on Windows and Linux is Garim's own code; Motion-JPEG is decoded by the system where it can be and by zune-jpeg on Linux | accepted |
| [0017](0017-working-format-capture-clock-and-framing.md) | One working format (BGRA), one capture clock, and a picture cropped to fill the output | accepted |
| [0018](0018-dumps-off-at-start-up.md) | The host switches off core dumps and error-report memory at start-up, by system calls of its own | accepted |
| [0019](0019-where-the-host-finds-its-runtime-and-model.md) | The host finds the ONNX Runtime library and the model inside its own installation, at fixed places beside the executable | accepted |
| [0020](0020-garims-own-top-bar-is-the-window-frame.md) | Garim's own top bar is the window frame: the system's buttons in a full-size content view on macOS, an undecorated transparent window on Windows and Linux | accepted |
| [0021](0021-windows-transport-shared-section-polled.md) | Windows transport: a read-only shared section of three frame slots that the filter polls, and a table of readers | accepted |
| [0022](0022-linux-virtual-camera-on-v4l2loopback.md) | The Linux virtual camera is a v4l2loopback device the host writes, held by a small helper when the host is not running | accepted |
| [0023](0023-the-loop-composes-and-previews-where-no-virtual-camera-is-fed.md) | Where no virtual camera is being fed, the loop still composes and previews | accepted |
| [0024](0024-a-landmark-model-converted-by-garim-and-mediapipes-pose-solver.md) | A face landmark model converted by Garim from Google's Face Landmarker, and MediaPipe's pose solver ported to Rust | accepted |
| [0025](0025-the-health-mask-is-a-rigid-3d-mesh-placed-by-the-heads-pose.md) | The health mask is a rigid 3D mesh derived from MediaPipe's canonical face, placed by the head's pose and drawn on the CPU | accepted |
| [0026](0026-opt-in-update-check.md) | A manual update check that only tells: one signed file from GitHub Releases, and the releases page opened by the user | accepted |
| [0027](0027-the-windows-installer-is-inno-setup-per-machine-and-ships-no-microsoft-runtime.md) | The Windows installer is Inno Setup, per machine, registers the camera, and ships no Microsoft runtime | accepted |
| [0028](0028-the-background-effect.md) | The background effect: blur or a picture behind the person, from MediaPipe's landscape Selfie Segmenter converted by Garim, on a thread of its own | accepted |
| [0029](0029-garim-updates-itself.md) | Garim updates itself: on macOS it checks, downloads and installs by itself, on by default | accepted |
| [0030](0030-the-users-own-picture-as-the-cover.md) | The user's own picture as the cover: the system's open panel on macOS and Windows, a bounded reader, one stored copy | accepted |
| [0031](0031-generated-default-backgrounds.md) | The default backgrounds are 24 generated pictures, bundled under the rule for generated images | accepted |
| [0032](0032-the-camera-is-opened-in-a-capture-process-that-the-host-ends.md) | The camera is opened in a capture process that the host ends at a bound; "resting" says only what Garim knows; a log file on Windows | accepted |
