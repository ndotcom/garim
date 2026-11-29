---
status: "accepted"
date: 2026-11-29
decision-makers: [project owner]
consulted: [research report §6]
informed: [contributors]
---

# Distribute directly via GitHub Releases, not app stores

## Context and Problem Statement

Garim installs a camera system extension on macOS and a COM-registered
DirectShow filter on Windows, and depends on a kernel module on Linux.
These are all restricted or impossible under Mac App Store sandboxing and
Microsoft Store packaging rules, and the app is GPL-3.0-or-later free
software without a revenue model to fund store fees and review cycles.

## Decision Drivers

- System-extension and driver installation requirements.
- GPL source-availability duty is easiest to satisfy with release tags.
- Opt-in, signature-verified update check (privacy invariant 3).
- Still meet platform trust requirements: Developer ID + notarization on
  macOS, Authenticode on Windows.

## Considered Options

1. GitHub Releases with signed archives/installers and an in-app opt-in
   updater verifying minisign signatures.
2. Mac App Store / Microsoft Store.
3. Package managers only (Homebrew, winget, Flathub/AUR).

## Decision Outcome

Chosen option: "GitHub Releases + opt-in updater", because it is the only
option compatible with the drivers we ship, keeps the user in control of
updates, and makes the corresponding source trivially available. Package
managers are additive later (option 3), not a replacement.

### Consequences

- Good, because one release workflow produces every platform artifact plus
  `SHA256SUMS`, and the source tag is public before binaries.
- Bad, because we pay for and manage code-signing ourselves (Apple
  Developer Program for Developer ID; a Windows certificate), and users must
  approve the system extension / driver manually.
- Bad, because discoverability is lower than a store.
- License consequence: release archives must contain `LICENSE`,
  `THIRD_PARTY.md`, `THIRD_PARTY_LICENSES.html` and model license files.

### Confirmation

`.github/workflows/release.yml` builds from a `v*` tag, attaches artifacts
and checksums, and (TODO) signs the update manifest; the updater refuses
unsigned metadata in tests.

## Pros and Cons of the Options

### GitHub Releases (chosen)

- Good, because of control, GPL compliance and zero fees beyond signing.
- Bad, because of self-managed signing and manual driver approval.

### App stores

- Good, because of trust and discoverability.
- Bad, because camera extensions, COM registration and kernel modules do not
  fit store sandboxes; review delays; GPL-and-store-terms friction.

### Package managers only

- Good, because of easy updates on Linux/macOS developers' machines.
- Bad, because the target audience (video-call users) largely does not use
  them; drivers still need signing.

## More Information

- `reports/가림 캠 필터 공개코드 조사.md` §6 (updater options: Velopack,
  self_update + minisign, cargo-dist limitations; rcodesign for Linux-CI
  notarization).
- `.github/workflows/release.yml` (skeleton).
