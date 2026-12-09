# Releasing Garim

What a release is made of and in which order. The macOS side (signing,
notarising, the disk image) is `platform/macos/README.md`; the update check
is ADR-0026. This file holds what ties them together. It grows as the
Windows rows and the published-file check land.

## The order before the first release

1. The release workflow has its `sign` job (`.github/workflows/release.yml`).
2. The maintainer makes the environment and the tag rule (below), then the
   update keys (ADR-0026, "Keys", steps 2 and 3).
3. The public keys enter the app as files under
   `crates/garim-app/src/updater/keys/`; the app builds its key list only
   from them, and the `sign` job verifies with the first of them.
4. The rehearsal: the tag `v0.0.1` on a branch that is never merged. It
   signs a real manifest and makes a draft, which is never published and is
   removed after the rehearsal's report. Its branch sets the workspace's
   version to 0.0.1 (the manifests and both lock files), or `tag check`
   refuses the tag. The rehearsal is not run before step 3: without a key `sign` fails and no draft exists to rehearse with.
5. The first release is 0.1.0. A tag is public and is never moved.

## What the maintainer sets on GitHub (no agent enters a secret)

- The environment `release`: deployment limited to selected TAGS, one tag
  rule `v*`, and no branch rule (a branch rule `v*` would let a branch named
  `v…` reach the key), administrator bypass off.
- A tag ruleset on `v*` with "Restrict creations", bypass for the
  maintainer only.
- The secret `GARIM_UPDATE_KEY` in that environment, made as ADR-0026
  says, with `-W` (no password): the job cannot answer a prompt.

As set on 2026-12-09 (on the maintainer's word, by the coordinator with
the maintainer's `gh` log-in): the environment with one tag rule `v*` and
no administrator bypass; two tag rulesets on `v*`: creation by a
repository admin only, and update and deletion by nobody; key 1 (id
ADA9FF19B9F20B0E) in the environment's secret, its file removed. Key 2
(id F436E4646D6BC866) is the maintainer's, kept on their Mac behind their
password; it has signed nothing yet, so it is unproven until used.

## A tag's run

`tag check` stops everything when the tag is not `v<workspace version>`.
`sign` writes `garim-update.txt` (the version, the UTC day the job ran,
and the oldest version that can read the file), signs it, reads it back the
way the app splits it and verifies it with the key file the app compiles.
`publish` needs `sign`: no signed manifest, no draft.

- The date shown beside a new version is the day `sign` ran, not the day
  the draft was published. A re-run on a later day signs the later day.
- A tag pushed before the secret existed: the failed `sign` job is re-run
  once the secret exists. Whether a re-run reads a secret added after the
  first attempt is not tried and not stated by GitHub's page on re-runs; if
  it does not, the version is released under the next patch number.
- The Windows setup programs (x64, ARM64) are built by the job
  `windows-setup`, which runs the installer's device tests on the very
  file it uploads; `publish` attaches them. They are not
  Authenticode-signed.
- Before a draft is published: the Linux `.tar.gz` archives in it are
  deleted (they hold no ONNX Runtime and no `SOURCE.txt`, and Linux is
  not released yet), and `SHA256SUMS`, which lists them, is replaced by
  one computed over the files that remain. `SHA256SUMS` is not signed: it
  tells a damaged download, not where a file came from. What is
  published is shown to the maintainer first.
- 0.1.0 is macOS only (the maintainer, 2026-12-09; `docs/roadmap.md`,
  section 9): it publishes the macOS disk image alone. The workflow does
  not know this yet. A tag's draft holds today the two Linux archives
  (`build`, x86_64 and aarch64), the two Windows Setups (`windows-setup`,
  x64 and ARM64), `garim-update.txt` and `SHA256SUMS`, which `publish`
  computes over those five files; the signed disk image is uploaded by
  hand afterwards (`platform/macos/README.md`), so `SHA256SUMS` does not
  list it. Until the workflow is changed, the Linux archives AND the
  Windows Setups are deleted from the draft before it is published, and
  `SHA256SUMS` is replaced by one computed over what remains, the disk
  image included. This is NOT yet what the workflow does: the change (no
  Windows or Linux files in a tag's draft, and sums over the published
  files) is owed, and goes through the six stages of `workflow.md`. The
  update manifest names no file and no system: `scripts/update-manifest.sh`
  writes the format, the version, the day and `min_reader` only, so it
  announces the version to every app that reads it. (Entered by the
  coordinator on 2026-12-09; wording to be reviewed by the maintainer.)

## Before a tag

- A manual run of `release.yml` on the commit to be tagged is green
  (it signs nothing and publishes nothing).
- A row that fails on a tag is started again only when it never ran (no
  runner took it) or the runner is known to be the cause; a row that ran
  and failed is a fault to find.
- No Windows Setup is published before its SmartScreen and Smart App
  Control rows have been done by hand on a real Windows and the maintainer
  has decided on what they show (ADR-0027: "Unsigned for the first release
  unless the guest rows change that").

## Pinned actions

Every action in `release.yml` is named by commit with its version in a
comment; a test holds that. Dependabot's monthly `github-actions` updates
move the pins. `ci.yml` is not pinned this way yet.
