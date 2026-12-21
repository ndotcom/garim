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
  macOS, Authenticode on Windows. [Not for the first Windows release:
  unsigned, maintainer 2026-12-21; ADR-0027. Entered by the coordinator
  on 2026-12-21; wording to be reviewed by the maintainer.]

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
  `SHA256SUMS`, and the source tag is public before binaries. [Changed:
  see "Amendment, 2026-12-09"; there is no combined `SHA256SUMS`.]
- Bad, because we pay for and manage code-signing ourselves (Apple
  Developer Program for Developer ID; a Windows certificate), and users must
  approve the system extension / driver manually.
- Bad, because discoverability is lower than a store.
- License consequence: release archives must contain `LICENSE`,
  `THIRD_PARTY.md`, `THIRD_PARTY_LICENSES.html` and model license files. [For the
  macOS disk image: see "Amendment, 2026-12-09".]

### Confirmation

`.github/workflows/release.yml` builds from a `v*` tag, attaches artifacts
and checksums, and (TODO) signs the update manifest; the updater refuses
unsigned metadata in tests. [Changed: see "Amendment, 2026-12-09"; a
tag's draft holds the signed update manifest alone.]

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

## Amendment, 2026-12-09: a tag's draft holds the signed manifest; checksums per file

[Changed 2026-12-16: since the signing moved into the tag's run, `publish`
needs `macos-dmg` alone and makes the draft holding no file, `attach` adds
the four signed files, and the manifest is attached by `sign-update.yml`:
ADR-0029's second amendment of that day and `docs/release.md`. What
follows is the arrangement of 2026-12-09.]

[Changed 2026-12-21: `publish` needs `macos-dmg`, `windows-setup` and
`release-files`; `attach` adds the four macOS files and the x64 Setup with
its `.sha256`; the manifest has a table per released target;
`docs/release.md`. Entered by the coordinator; wording to be reviewed by
the maintainer.]

What a tag's run of `.github/workflows/release.yml` attaches: a DRAFT
release that holds the signed update manifest `garim-update.txt` and
nothing else. Its job `publish` needs `sign` (the manifest) and
`macos-dmg` (the build of the disk image, the platform being released);
the Linux archives and the Windows setup programs are still built on
every run, as checks and workflow artifacts, are not attached, and do not
hold the draft back. The signed, notarised and stapled macOS disk image is
made on the maintainer's Mac by `platform/macos/scripts/release.sh` from
the run's unsigned image, and attached to the draft by hand
(`docs/release.md`).

The rule: a platform's file is attached where it is made, with a checksum
written by the tool that made it. There is no combined checksum file.
Why: the disk image is made outside CI, after the run, so a combined file
made by the run was never right: it did not list the image. A file
regenerated by hand after the upload would be one more step to forget.
The update manifest gets no checksum: it is minisign-signed and verified
by the app with its bundled key. Until `release.sh` writes the image's
checksum file (a separate change), a release carries GitHub's own SHA-256
digest of each asset and the image's notarised and stapled signature.

The license consequence above, restated for the disk image: the app
inside it must carry `LICENSE`, `THIRD_PARTY.md`,
`THIRD_PARTY_LICENSES.html` and the model license files, as a release
archive had to.

Precedents (read at source on 2026-12-09):

- ripgrep (`BurntSushi/ripgrep`, `.github/workflows/release.yml` at
  3e85c6c148fd, l.288, l.303): each job writes `<archive>.sha256` and
  uploads it with its archive to a draft made first.
- WezTerm (`wez/wezterm`, `.github/workflows/gen_macos_tag.yml` at
  26f958c00435, l.128, l.138): one `.sha256` per zip, uploaded together;
  each platform workflow does the same.
- KeePassXC (`keepassxreboot/keepassxc`, `release-tool.py` at
  2bc4c186808a, l.1095, l.1137, l.1182): on the maintainer's machine, not
  in CI, the tool that notarises and signs also writes a `.DIGEST` next to
  each file.
- Syncthing (`syncthing/syncthing`,
  `.github/workflows/build-syncthing.yaml` at 470040881583, l.698,
  l.701-706): one combined `sha256sum.txt`, signed, made once after every
  package exists. It can, because every platform, macOS signing and
  notarisation included (l.406, l.503), is built inside CI before its
  publish job, which needs all of them (l.646-653, l.845-848).
- Alacritty (`alacritty/alacritty`, `.github/workflows/release.yml` at
  966f93a352ae): no checksum step; each job uploads into a draft.
- GitHub (changelog, 2025-06-03, "Releases now expose digests for release
  assets"): a SHA-256 digest is computed and shown for every uploaded
  release asset, and the API returns it.

Where they disagree: projects that attach in stages write one checksum
per file, by the tool that made it (ripgrep, WezTerm, KeePassXC); a
project that builds and signs everything in CI can make one combined
file (Syncthing); Alacritty writes none and leaves it to GitHub's digest.
Garim attaches in stages and makes its image outside CI, so it follows
ripgrep, WezTerm and KeePassXC, and KeePassXC most closely (the
maintainer's machine writes the sum where it notarises). On what
`publish` waits for, it follows ripgrep, WezTerm and Alacritty (a
platform waits only for what it uploads), not Syncthing (one failure
blocks all).

Release arrangements are delegated to the coordinator: ADR-0026's front
matter reads "decision-makers: [maintainer (release arrangements
delegated to the coordinator, 2026-12-08)]". Entered by the coordinator on
2026-12-09 under that delegation; reported to the maintainer; wording to
be reviewed by them.
