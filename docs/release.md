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
`publish` needs `sign` and `macos-dmg`: no signed manifest, or no build
of the disk image, no draft. The draft it makes holds `garim-update.txt`
alone; nothing else of the run is attached.

- The date shown beside a new version is the day `sign` ran, not the day
  the draft was published. A re-run on a later day signs the later day.
- A tag pushed before the secret existed: the failed `sign` job is re-run
  once the secret exists. Whether a re-run reads a secret added after the
  first attempt is not tried and not stated by GitHub's page on re-runs; if
  it does not, the version is released under the next patch number.
- The signed, notarised and stapled disk image is made on the
  maintainer's Mac by `platform/macos/scripts/release.sh` from the run's
  unsigned image and licence page (`platform/macos/README.md`, "Release"),
  and attached to the draft by hand together with the checksum file
  `release.sh` writes beside it, `Garim-<x.y.z>-macos-arm64.dmg.sha256`
  (one line, `<64 hex>  <image name>`; `shasum -a 256 -c` verifies it
  beside the image). There is no combined
  checksum file: a platform's file is attached where it is made, with a
  checksum written by the tool that made it (ADR-0003, amendment of
  2026-12-09).
- The Linux archives (`build`, x86_64 and aarch64) and the Windows setup
  programs (`windows-setup`, x64 and ARM64; built with the installer's
  device tests run on the very file uploaded; not Authenticode-signed) are
  built on every run as checks and uploaded as workflow artifacts. They
  are not attached to the draft, and `publish` does not wait for them.
- 0.1.0 is macOS only (the maintainer, 2026-12-09; `docs/roadmap.md`,
  section 9): it publishes the disk image alone. The update manifest names
  no file and no system: `scripts/update-manifest.sh` writes the format,
  the version, the day and `min_reader` only, so it announces the version
  to every app that reads it. (Entered by the coordinator on 2026-12-09;
  wording to be reviewed by the maintainer.)
- When `macos-dmg` was cancelled for want of a runner, `publish` is
  skipped and no draft is made; "Re-run failed jobs" runs both again
  without touching the tag. Whether the re-run still finds the manifest
  `sign` uploaded in the first attempt is not known: after such a re-run
  the draft is checked as below.

## Before a tag

- A manual run of `release.yml` on the commit to be tagged is green
  whole (it signs nothing and publishes nothing: `sign` and `publish` do
  not run in a manual run, so only a tag proves them).
- A red `build` or `windows-setup` row on a tag's run does not stop a
  macOS release, and is a fault to find before the next tag; the manual
  run before the tag must still be green whole.
- A row that fails on a tag is started again only when it never ran (no
  runner took it) or the runner is known to be the cause; a row that ran
  and failed is a fault to find.
- No Windows Setup is published before its SmartScreen and Smart App
  Control rows have been done by hand on a real Windows and the maintainer
  has decided on what they show (ADR-0027: "Unsigned for the first release
  unless the guest rows change that").
- For a release that carries a Windows Setup: the last run of
  `runtime-rule.yml` on `main`, scheduled or by hand, is green and younger
  than 8 days. A schedule GitHub
  disabled after 60 days without activity in the repository is enabled
  again (Actions, the workflow, "Enable workflow") and run by hand.

## The weekly runtime-rule check

`.github/workflows/runtime-rule.yml` runs every Monday, by hand
(`workflow_dispatch`), and on a pull request that touches
`platform/windows/installer/`, `platform/windows/scripts/`,
`scripts/fetch_onnxruntime.py` or the workflow. On the x64 and the ARM64
runner it downloads the Visual C++ runtime package from the address the
Windows Setup fetches it from (`garim.iss`), which serves whatever version
Microsoft has made current, and applies Setup's own rule for that package
to it (`installer.tests.ps1 -Only RuntimeRule`, described in
`platform/windows/installer/README.md`). It is a monitor of a file
Microsoft serves, not a test of a change, and gates nothing; it is not part
of `ci-ok`. The package is never started and never uploaded.

A green run ends the rule step with `runtime-rule: accepted`. A red run is
one of these, told apart by the step that failed and its last line:

- (a) The step "download Microsoft's package" failed, with a line
  beginning `could not download Microsoft's package:`: the address did not
  answer after six attempts, answered with another status, led to
  `www.bing.com` (aka.ms does not know the short link), or served a file
  that is not a Windows program. A step that ran out of its 10 minutes is
  this cause too. Run it again later; if it stays red, Microsoft moved the
  address, and the Windows lane changes `garim.iss`.
- (b) `runtime-rule: refused`: the rule ran and did not accept the
  package. Microsoft changed the package or its signing (a new signer's
  name, product name, size or packaging), or, rarely, a body was cut off
  without a length, or the package Microsoft serves is older than the
  runtime minimum the bundled ONNX Runtime needs (the line
  `runtime minimum: …` in the run): then a Setup with that ONNX Runtime
  cannot be shipped until Microsoft's package or the bundled runtime
  changes. Read the mode's `FAIL` line (it also prints when a
  check of the mode failed after the rule's lines), and compare the
  printed size and SHA-256 with a second download. The Windows lane looks
  before any Setup is published: a user without the runtime would meet a
  Setup that refuses Microsoft's own package.
- (c) The step "fetch ONNX Runtime" failed: the NuGet download of ONNX
  Runtime, which gives the rule the runtime minimum the shipped Setup has.
- (d) `runtime-rule: did not run`: the check itself broke (the mode
  printed none of the rule's lines). The Windows lane looks.
- (e) The step "the address" failed: `garim.iss` does not name exactly
  one `https://aka.ms/` address for this architecture (the workflow
  accepts only such an address; if the Windows lane ever moves to
  another, the pattern in the workflow and its test change in the same
  pull request).

A step or a job that ran out of time, a failed checkout or Python set-up,
or a cancelled run has no verdict line: run it again.

GitHub mails a failed scheduled run to the account that last changed the
workflow's cron line; the coordinator's regular check reads the runs
either way. (Entered by the coordinator on 2026-12-09; wording to be
reviewed by the maintainer.)

## Check the draft before publishing

Run by whoever publishes, after the disk image has been attached and
before the draft is published:

```
gh api 'repos/ndotcom/garim/releases?per_page=100' --jq '[.[]|select(.tag_name=="v<x.y.z>")]|length'
gh api 'repos/ndotcom/garim/releases?per_page=100' --jq '.[]|select(.tag_name=="v<x.y.z>")|.assets[]|[.name,(.digest|ltrimstr("sha256:"))]|@tsv'
```

- The first prints 1: exactly one release carries the tag.
- The second lists the draft's files with GitHub's SHA-256 of each. The
  names are exactly `garim-update.txt`, `Garim-<x.y.z>-macos-arm64.dmg`
  and `Garim-<x.y.z>-macos-arm64.dmg.sha256`. The image's hex equals the
  `sha256` line `release.sh` printed, and the hex inside the checksum
  file (`gh release download v<x.y.z> -p '*.dmg.sha256' -O -`).
- `--paginate` is not used: `length` would then be counted per page.

Why: the app reads `releases/latest/download/garim-update.txt` (ADR-0026),
so a release published without its image tells every app of a version
whose page has no file. What is published is shown to the maintainer
first. (Entered by the coordinator on 2026-12-09; wording to be reviewed
by the maintainer.)

## Pinned actions

Every action in `release.yml` is named by commit with its version in a
comment; a test holds that. Dependabot's monthly `github-actions` updates
move the pins. `ci.yml` and `runtime-rule.yml` are not pinned this way yet.
