---
paths:
  - "platform/macos/**"
  - "**/*.swift"
---

# macOS: CMIO Camera Extension (Swift)

- The virtual camera is a Core Media I/O **Camera Extension** (system
  extension; the Swift code builds for macOS 12.3, the host bundle needs
  14: `platform/macos/README.md`). Never add DAL plug-in code: DAL is disabled since
  macOS 14.1.
- The extension is a separate target with its own bundle id, entitlements and
  Developer ID provisioning profile; the host app embeds it and activates it
  with `OSSystemExtensionRequest`. The host must run from `/Applications`.
- Design reference: OBS `mac-virtualcam` camera extension (GPL-2.0-or-later,
  copying allowed with attribution) and `ldenoue/cameraextension` (MIT).
  Keep original copyright headers on any copied file and list it in
  `THIRD_PARTY.md`.
- Wake/sleep: the source stream's list of streaming clients is the
  authoritative "someone is reading us" signal (`startStream`/`stopStream`
  alone miss a reader that is killed). The extension pushes the count to
  the host as a custom device property (ADR-0011); the host, not the
  extension, decides when to open the physical camera.
- Host absence: if the host stops sending frames, the
  extension emits its own placeholder, never a stale frame older than the
  configured timeout. (The driver's rule is unchanged by ADR-0004's
  amendment of 2026-12-03: a late host may send its last frame again
  within its own bound.) The placeholder is the neutral frame while a start of
  the host is under way and its start-up allowance has not ended, and the
  "Garim is not running" picture otherwise (the bundled
  `not-running.png`, decoded once at start; a picture that cannot be
  loaded is the neutral frame; the allowance is 10 s; from the
  extension's version 1.0.3) (ADR-0012; the clause entered on
  the maintainer's word of 2026-12-08, "응"). On macOS "a start is under
  way" is counted: the placeholder is the neutral frame while within the
  start-up allowance counted from the latest of a host frame, a reader's
  stream start (the reader count leaving zero) and a wake seen by the
  source stream's own ticks, and the picture otherwise; the picture has
  no words and is one for every language (ADR-0012 rule 1's amendment of
  2026-12-27; maintainer, 2026-12-27: "전부 권고대로 진행"; entered by the
  coordinator; wording to be reviewed by them).
- The agent may run `codesign`, `rcodesign`, `systemextensionsctl` and the
  notarisation tools (`xcrun notarytool`, `xcrun stapler`) on the
  maintainer's Mac, for development builds and for the signing tasks in
  `docs/roadmap.md`. Report every such command with its result. Signing
  identities, profiles and notarisation credentials stay in the keychain:
  never write them to the repository, a log or a file under the project,
  and never change System Integrity Protection.
- Swift style: `swift-format` defaults, 4-space indent, no force-unwraps in
  extension code. Build with `xcodebuild` only on macOS.

- The extension's one outgoing signal is the Darwin notification
  `me.netwalk.garim.camera-reader-started`, posted with `notify_post` only
  where its reader count leaves zero; it carries nothing but its name
  (ADR-0012 item 2 and its amendment of 2026-12-27; (entered by the coordinator on 2026-12-27 on the maintainer's word of that day, "최대한 다 구현하고 공개"; wording to be reviewed by them)).
