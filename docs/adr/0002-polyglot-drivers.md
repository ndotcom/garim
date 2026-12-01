---
status: "accepted"
date: 2026-11-29
decision-makers: [project owner]
consulted: [research report §4, §5, §6]
informed: [contributors]
---

# Rust core with native Swift (CMIO) and C++ (DirectShow) drivers

## Context and Problem Statement

Every layer of Garim has a usable Rust crate except the virtual camera.
macOS requires a Core Media I/O Camera Extension (a Swift/ObjC system
extension; DAL plug-ins are disabled since macOS 14.1). Windows user-mode
options are a DirectShow source filter (COM DLL; x86, x64 and, since ADR-0009,
Arm64X) or a Media
Foundation virtual camera (Windows 11 only). Linux uses the external
v4l2loopback kernel module or a PipeWire node. The question is which
language each piece is written in and where the boundary sits.

## Decision Drivers

- Reuse of proven driver code (OBS camera extension and win-dshow,
  `ldenoue/cameraextension`, `tshino/softcam`) now permitted by ADR-0001.
- Apple's extension toolchain and entitlements are Swift/Xcode-centric;
  DirectShow base classes and COM registration are C++-centric.
- Keep all vision/render/policy logic in one language (Rust) so the
  fail-closed state machine is implemented and tested once.
- The driver must know when a consumer starts/stops reading (wake/sleep) and
  must itself fail closed when the host stops sending frames.

## Considered Options

1. Pure Rust everywhere, binding CMIO/DirectShow via `objc2`/`windows-rs`.
2. Rust core + native drivers (Swift CMIO extension, C++ DirectShow filter),
   connected by a versioned shared-memory/IPC contract.
3. Wrap an existing GPL virtual camera (OBS/AkVCam) as a separate installed
   product and only feed it frames.

## Decision Outcome

Chosen option: "Rust core + native drivers", because the macOS extension
and the Windows filter are small, well-trodden native components we can
start from existing code, while everything with privacy semantics lives in
Rust. The IPC contract (frame ring + control events) is defined once in a
C header generated from Rust (`cbindgen`) and consumed by both drivers.
Amended 2026-11-30 by ADR-0011: on macOS there is no ring and no generated
header; the host feeds the extension's sink stream through Core Media I/O.
Amended 2026-12-02 by ADR-0021: on Windows the frames cross in a shared
section of three slots that the filter polls, with a table of readers,
and the layout's C header is generated from Rust with `cbindgen` and
checked in. Linux is decided by its own transport ADR.

### Consequences

- Good, because driver code can be adapted from OBS (GPL-2.0-or-later) and
  MIT projects with attribution; years of compatibility fixes come along.
- Good, because wake/sleep signals (`startStream`/`stopStream`,
  `Run/Pause/Stop`, `V4L2_EVENT_PRI_CLIENT_USAGE`) are available exactly
  where the native code runs.
- Bad, because the repo is trilingual; CI needs macOS and Windows runners
  and separate build systems (Xcode, CMake/MSVC).
- Bad, because the host and drivers can drift; the IPC header is versioned
  and any change requires an ADR.
- License consequence: copied driver files keep their headers and are listed
  in `THIRD_PARTY.md`; v4l2loopback is never bundled.

### Confirmation

`platform/macos` and `platform/windows` build in CI on their OS; an
integration test feeds frames through the IPC ring to a test consumer and
asserts the driver emits a placeholder frame after the freshness timeout
(on macOS: through the sink stream, with the tests ADR-0011 names).

## Pros and Cons of the Options

### Pure Rust

- Good, because one toolchain.
- Bad, because `objc2-core-media-io` covers the host-side C API, not the
  extension target, and system-extension packaging still needs Xcode;
  DirectShow base-class ports in Rust do not exist.

### Rust core + native drivers (chosen)

- Good, because it matches how every shipping virtual camera is built.
- Bad, because of the trilingual CI described above.

### Reuse OBS/AkVCam as a separate product

- Good, because zero driver code.
- Bad, because installing another product's driver is a poor user
  experience, the wake/sleep signal is not exposed, and we would depend on
  their release cadence and code-signing.

## More Information

- `reports/가림 캠 필터 공개코드 조사.md` §4 (virtual camera), §5 (camera-in-use
  detection), §6 (signing and distribution).
- `.claude/rules/swift-cmio.md`, `windows-dshow.md`, `linux-vcam.md`.
