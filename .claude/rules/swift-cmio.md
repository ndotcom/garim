---
paths:
  - "platform/macos/**"
  - "**/*.swift"
---

# macOS: CMIO Camera Extension (Swift)

- The virtual camera is a Core Media I/O **Camera Extension** (system
  extension, macOS 13+). Never add DAL plug-in code: DAL is disabled since
  macOS 14.1.
- The extension is a separate target with its own bundle id, entitlements and
  Developer ID provisioning profile; the host app embeds it and activates it
  with `OSSystemExtensionRequest`. The host must run from `/Applications`.
- Design reference: OBS `mac-virtualcam` camera extension (GPL-2.0-or-later,
  copying allowed with attribution) and `ldenoue/cameraextension` (MIT).
  Keep original copyright headers on any copied file and list it in
  `THIRD_PARTY.md`.
- Wake/sleep: `startStream`/`stopStream` (and `authorizedToStartStream`) are
  the authoritative "someone is reading us" signal. Forward them to the host
  over the agreed IPC (custom CMIO property or XPC); the host, not the
  extension, decides when to open the physical camera.
- Fail closed also applies here: if the host stops sending frames, the
  extension emits its own placeholder (blank/branded) frame, never a stale
  frame older than the configured timeout.
- Do not call `systemextensionsctl`, `codesign` or notarization tools from
  the agent; describe the command and let the user run it.
- Swift style: `swift-format` defaults, 4-space indent, no force-unwraps in
  extension code. Build with `xcodebuild` only on macOS.
