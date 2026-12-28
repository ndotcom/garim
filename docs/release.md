# Releasing Garim

What a release is made of and in which order. The macOS side (signing,
notarising, the disk image) is `platform/macos/README.md`; the update check
is ADR-0026. This file holds what ties them together. It grows as the
Windows rows and the published-file check land.

## A release, step by step

A real release, with the disk image signed in GitHub's run. Each step
points at the section below that holds its detail.

1. Every item of "Before a tag" holds: no release is held back by the
   install slices, the update rehearsal has passed (before 0.1.0), and
   the camera extension's `VERSION` is right for this release.
2. The version's pull request to `main` sets the workspace's version to
   `<x.y.z>` in the manifests and both lock files, as the rehearsal
   branches do it (`tag check` and the signing workflow refuse a tag that
   is not `v<workspace version>`). `platform/macos/CameraExtension/VERSION`
   is left untouched unless the extension changed; then its version, its
   digest and its `profile-expires` change as "Before a tag" says.
3. A manual run of `release.yml` on `main` at that pull request's merge
   commit is green whole ("Before a tag"). It builds the unsigned image
   with form B of `release.sh`, so it proves form B's checks, the
   five-year check of the extension profile's day among them; it never
   signs and never publishes. The result of CI's ARM64 Setup job at that
   commit is read and recorded ("Before a tag", the read of CI's ARM64
   job).
4. The tag `v<x.y.z>` is created on that merge commit and pushed. The tag
   rulesets let only a repository admin create a `v*` tag, so it is
   created by the maintainer, or with their `gh` log-in on their word
   ("What the maintainer sets on GitHub").
   From a checkout that has that commit:
   `git tag v<x.y.z> <the merge commit's full hash>`, then
   `git push origin refs/tags/v<x.y.z>`, once; before it,
   `git ls-remote --tags origin 'v<x.y.z>'` must return nothing (as done
   for `v0.0.5` on 2026-12-17).
   A tag is public and is never moved.
5. The tag's run: `tag check`, `windows-setup`, `release-files`,
   `macos-dmg`, `hand-over`, `sign`, `publish` and `attach` ("A tag's
   run"). When it is green the tag's one draft holds six files: the four
   macOS files and the x64 Setup with its `.sha256`. The zip's SHA-256 is
   read from the `sign` job ("Where the zip's SHA-256 is read", under "A
   tag's run"), the Setup's from `windows-setup`'s line `setup-sha256`
   ("Where the Setup's SHA-256 is read").
6. The look at the signed files, on a Mac, after `attach` ("The look at
   the signed files").
7. The start before the signature, on the maintainer's word for that
   release, with the zip downloaded from the draft ("The start before
   the signature").
8. `sign-update.yml`, started on the tag with `zip_sha256` and
   `setup_x64_sha256` (the hex of `windows-setup`'s `setup-sha256` line,
   never a hash computed from the draft), on the maintainer's word for
   that release ("The signing workflow"). The draft then holds seven
   files.
9. The check of the draft ("Check the draft before publishing").
10. The maintainer's word to publish, after what goes out has been shown
    to them.
11. The draft is published.

A signing rehearsal `v0.0.<n>` differs in these points ("The order before
the first release", item 4): the version is set on a branch that starts
from `main` and is never merged, and the tag goes on that branch's commit
(step 2 has no pull request, and step 3, where it is run, runs on that
branch); steps 10 and 11 are done only for a rehearsal the maintainer has
given their word to publish (item 5 there: `v0.0.6` and `v0.0.7` were
published on 2026-12-21 as normal releases); and the draft of any other
is not published and is removed only on the maintainer's word.

## The order before the first release

1. The release workflow makes the draft (`.github/workflows/release.yml`,
   job `publish`), and the workflow `.github/workflows/sign-update.yml`,
   started by hand, signs the update manifest and attaches it (ADR-0029,
   section 4).
2. The maintainer makes the environment and the tag rule (below), then the
   update keys (ADR-0026, "Keys", steps 2 and 3).
3. The public keys enter the app as files under
   `crates/garim-app/src/updater/keys/`; the app builds its key list only
   from them, and the signing workflow's job `sign` verifies with the first
   of them.
4. The signing rehearsal: a tag `v0.0.<n>`, the next number not yet used,
   on a branch that is never merged and starts from a `main` that holds
   `sign-update.yml`. Its run makes a draft, signs and notarises the disk
   image and the update file and attaches the four files (jobs `sign` and
   `attach`, below), and the signing workflow signs a real manifest
   and attaches it. The branch sets the workspace's version to 0.0.<n>
   (the manifests and both lock files), or `tag check` and the signing
   workflow refuse the tag. The signing rehearsal is not run before step
   3: without a key the signing workflow's `sign` fails and nothing is
   signed. What only this rehearsal can prove, each failing safe if it
   does not hold (beside each, as of 2026-12-23, what rehearsals 0.0.5,
   0.0.6 and 0.0.7 showed):
   - the environment hands the key to a dispatch on a tag;
     seen at rehearsals 0.0.6 and 0.0.7 (runs 50740795002 and
     50747383136 of 2026-12-21, each started with `gh workflow run
     sign-update.yml --ref v0.0.<n>`): the job that signs, in the
     environment, passed and the manifest it signed was attached (the
     run before them, 48756232754 of 2026-12-11, was a start on `main`
     and failed);
   - the job token, with `contents: write`, lists a draft, downloads a
     draft's file by its id (if `gh api` does not follow the download's
     redirect, the hash comparison refuses; the line for the fix is
     `gh release download --repo "$GITHUB_REPOSITORY" "$GITHUB_REF_NAME"
     -p "$name" -D "$RUNNER_TEMP"`), and `gh release upload` finds the
     draft by its tag;
     listing the draft and `gh release upload` by the tag: seen at
     rehearsal 0.0.5 (run 49923507798), where `release.yml`'s `attach`,
     with the same permission, does both and passed; the download by id:
     seen at rehearsals 0.0.6 and 0.0.7 (runs 50740795002 and
     50747383136): the signing workflow's first job downloads the zip by
     its id with `gh api`, compares its hash with the input and refuses
     when they differ, and it passed in both;
   - an asset's `state` is `uploaded` as soon as `gh release upload`
     returns, and `gh release upload` without `--clobber` refuses a name
     that exists (not relied on: the re-check refuses first);
     the first half: seen at rehearsal 0.0.5 (run 49923507798): `attach`
     reads the release back right after its upload and requires each of
     the four files' `state` to be `uploaded`, and it passed; the refusal
     of an existing name: open;
   - the pinned release action makes a draft with no file, and what it
     does on a re-run when a draft exists;
     the draft with no file: seen at rehearsal 0.0.5 (run 49923507798):
     `attach` requires the draft to hold exactly the four names after its
     upload, and it passed; the re-run: open;
   - a re-run of one job reuses the earlier attempt's `needs` outputs and
     can read its artifact, and a half-uploaded asset's state;
     open: runs 49923507798, 50737224040 and 50743914218 each had one
     attempt and no job of them was re-run;
   - `actionlint` runs shellcheck on the `run:` blocks: open (not
     looked at in a run's log).
5. The update rehearsal of ADR-0029 ("How the rehearsal is done", R-1)
   publishes two 0.0.x releases, each only on the maintainer's word for
   that release, after what goes out has been shown to them (the check
   before publishing, below). A signing rehearsal's draft that is not one
   of those releases is removed after its report, and only on the
   maintainer's word. The drafts of 0.0.4 and 0.0.5 were removed on
   2026-12-21 on the maintainer's word of that day (`gh release delete
   <tag> --yes`, without `--cleanup-tag`: both tags stay); 0.0.5's
   signed files existed only on that draft, so the try of 0.0.5 on the
   maintainer's other Mac was not made and cannot be made with 0.0.5.
   The two releases were published on 2026-12-21: `v0.0.6` and
   `v0.0.7`.
   What a person looks at on the real screen in the update rehearsal,
   for the pressed update (slices G9b2 and G9d; none of it can be seen
   by a test):
   - a press of 지금 설치 with the Version screen kept in front: the
     download's progress, then "installing" (at most 38 seconds before
     the install begins: the fresh read of the extension, one wait for a
     set-up request, one for a loop that ends within 2 seconds), then
     the new version's window in front, the camera working, the
     settings kept;
   - the same press, the user leaving the Version screen before the
     download ends: the file rests at Ready, nothing is installed, and
     a second press installs it;
   - during "installing", each of these stops it and leaves the old
     version running: another app opening Garim Camera, a change of
     screen, the lid closed and opened, Quit;
   - a logout or a system Quit while the last window is up (no usable
     Garim at the installed path) is held until the user closes that
     window: looked at only if that state can be produced safely on the
     rehearsal Mac; otherwise said as not looked at;
   - five strings of the Version screen are drafts and are read on the
     real screen then.
   One more look on the real screen, for the background picker (#851;
   a key an agent sends is the virtual key itself, so only a person's
   keyboard shows it):
   - on the Mac's own keyboard: in the background picker, Fn+Down moves
     the cursor a page and Fn+Left goes to the first picture; the picker
     scrolls with the wheel, the bar and the keys, in both themes.
6. The first release is 0.1.0. A tag is public and is never moved.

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

For signing and notarising the macOS image in the tag's run (ADR-0029,
amendment of 2026-12-16; the maintainer, 2026-12-15: "나로 해"):

- A second environment, `developer-id`: deployment limited to selected
  TAGS, one tag rule `v*`, no branch rule, administrator bypass off, no
  required reviewer.
- Seven secrets in that environment, entered by the maintainer and by
  nobody else: `DEVELOPER_ID_P12_BASE64` (the Developer ID Application
  identity exported from Keychain Access's "My Certificates" as a .p12,
  base64) and `DEVELOPER_ID_P12_PASSWORD` (the export's own password);
  `APP_PROFILE_BASE64` and `EXTENSION_PROFILE_BASE64` (the two Developer
  ID provisioning profiles, base64); `NOTARY_KEY_P8` (the App Store
  Connect API key file's text as it is, not base64), `NOTARY_KEY_ID` and
  `NOTARY_ISSUER_ID`.

As set on 2026-12-15 by the maintainer themselves: the environment with
its tag rule, bypass switched off, and the seven secrets (an agent read
their names and dates only). Verified as of rehearsal 0.0.5 (run
49923507798, 2026-12-17): its `sign` signed, notarised and stapled with
them, and its four files were verified on the development Mac, so the
values are right and the notary key's role is enough.

## A tag's run

`tag check` stops everything when the tag is not `v<workspace version>`.
The targets released are those of `scripts/release-targets`
(`macos-arm64` and `windows-x64` for 0.1.0); a test ties the list to
`windows-setup`'s rows. `publish` needs `macos-dmg`, `windows-setup` and
`release-files`, with no status function: if the disk image or the Setup
was not built, or the Setup's files were refused, no draft is made. The
draft has generated notes; the run's last job attaches the four macOS
files and the Setup with its `.sha256` to it. The ARM64 Setup is not
built in this run: `ci.yml`'s installer job builds and tests it on every
push to `main` ("Before a tag", the read of CI's ARM64 job).

- The Windows x64 Setup (ADR-0027) is built by `windows-setup`, whose
  installer tests install, upgrade and remove the very file then
  uploaded. The tests write `release-built.sha256` right after they build
  the release variant; the step "the release Setup's SHA-256 (the
  sign-update input)" requires exactly one Setup, hashes it, requires
  that hash to equal the 64 hex digits the installer tests wrote into
  `release-built.sha256` right after they built the release Setup (so the
  bytes did not change between the build and the upload; it proves
  nothing about the build itself; a missing file stops the step), writes
  `<name>.sha256` beside it as `<hex>  <name>` and prints
  `setup-sha256 <name> <hex>`. The hash is the job's one output
  `setup_sha256`, which only that step writes. The artifact
  `archive-windows-x64` holds the Setup and its `.sha256`. Not
  Authenticode-signed.
- `release-files` runs on every run, a manual one too: it downloads
  `archive-windows-x64` by name and checks with `scripts/check-draft.sh
  files … --windows --built windows-x64=<setup_sha256>` that it holds
  exactly the Setup and its `.sha256`, that the `.sha256` is right and
  that the Setup is the one `windows-setup` hashed. It holds no token and
  uploads nothing.
- Where the Setup's SHA-256 is read in a tag's run: the line
  `setup-sha256 <name> <hex>` of `windows-setup`'s step "the release
  Setup's SHA-256 (the sign-update input)", in the latest attempt;
  `attach` prints the same line after it has compared it. A re-run of
  `attach` alone keeps `windows-setup`'s output of the earlier attempt
  (GitHub: jobs that are not re-run keep their outputs); a re-run of
  `windows-setup` re-runs the jobs that need it and gives a new hash,
  which is then the one read.

- The signed, notarised and stapled disk image and the update file are
  made by the run itself, in three jobs after `macos-dmg` (ADR-0029,
  amendment of 2026-12-16):
  - `macos-dmg` builds the unsigned image as a check and, beside it, the
    unsigned bundle's archive (`release.sh --unsigned --for-signing`),
    and hands the archive's SHA-256 on as a job output.
  - `hand-over` downloads the archive and compares its hash with that
    output. It holds no secret and names no environment, and it runs on
    a manual run from any branch too: that is how the hand-over is tried
    before a tag depends on it.
  - `sign` runs for a `v*` tag only, in the environment `developer-id`,
    with a read-only token. It compares the hash again before any
    secret is in a step's environment, makes a temporary keychain,
    makes sure Apple's Developer ID intermediate certificate is present
    (fetched from Apple and compared with a pinned SHA-256 if not),
    writes the two profiles and the notary key from the secrets, and
    calls `release.sh --sign-bundle …`, which checks the archive's hash
    once more, then signs, notarises and staples and builds nothing.
    Its last step removes the keychain and the key files, also after a
    failure. The job has 80 minutes; each wait on the notary service
    ends after 30.
  - `attach` holds the only write token besides `publish`'s and no
    environment. It downloads the signed macOS files and
    `archive-windows-x64` by name into one directory; finds the tag's one
    draft with the token; then, in a step without the token, requires the
    draft `empty` and checks the six files with `check-draft.sh files …
    --built windows-x64=<setup_sha256>` (a `--built` refusal means the
    downloaded Setup is not the one `windows-setup` hashed: nothing is
    uploaded, and the version is spent); uploads the six in one
    `gh release upload`, without `--clobber`; reads the release back with
    the token; and, without it, requires the draft `complete`. That
    read-back checks the draft's names and that each is uploaded, not the
    uploaded bytes' digests; those are compared in `sign-update.yml`
    before anything is signed. No step that holds the token runs a script
    from the checkout; an earlier step of the same job could still write
    `GITHUB_ENV` or `GITHUB_PATH`, and the scripts are this repository's
    own.
  - `attach`'s new steps run for the first time at the first tag that
    carries them (a manual run skips `attach`): a fault there spends that
    version, which is what a rehearsal number is for.
- STATED PLAINLY: the two archives travel between jobs as workflow
  artifacts, kept for one day. The repository is public, so for that
  day anyone signed in to GitHub can download the signed, notarised
  image from the run's page, before the maintainer has looked at it and
  whether or not the draft is ever published (the maintainer accepted
  this on 2026-12-15: "괜찮아"). And a GitHub log-in with admin rights
  on the repository is now enough to produce a signed, notarised Garim:
  what stands between is who may create `v*` tags and the environment's
  tag rule.
- When a job fails: a failed `sign` may be re-run by itself (the same
  archive, the same hash; a re-run of all jobs builds a new archive and
  the hash check follows it); a notarisation that Apple accepts but
  whose ticket is not yet served fails at stapling and passes on a
  re-run; a failed `attach` after a partial upload refuses on every
  re-run until every asset on the draft is deleted by its id, after the
  run has ended; then `attach` alone is re-run (the remedy below); a
  re-run of `publish` can leave two drafts, and `attach` refuses then:
  delete the extra draft.
- A partial draft (an upload broke mid-way: any subset of the six files
  may be there, as `gh` uploads in parallel and retries), on the
  maintainer's word, by the coordinator's worker with `gh`: (1) wait
  until the run has completed, or `gh run cancel <run>` while a job is
  still queued or running (re-running one job of a run in progress is
  neither documented nor measured, so this comes first); (2) delete EVERY
  asset on the draft by its id (the draft's id from the listing under
  "The signing workflow", then
  `gh api repos/ndotcom/garim/releases/<draft id> --jq '.assets[]|[.id,.name,.state]|@tsv'`;
  each deleted with `gh api -X DELETE repos/ndotcom/garim/releases/assets/<id>`);
  (3) `gh run rerun --job <attach's job id>`. Within one day, while the
  signed macOS artifact is kept; after that "Re-runs after a day" below
  holds. Never `--clobber`. If an archive downloaded inside
  a job carries a quarantine attribute, `release.sh` refuses it with
  that sentence. Measured at rehearsal 0.0.5 (run 49923507798,
  2026-12-17): the archive downloaded inside the job carried no
  quarantine attribute (`sign` passed), and the agreed remedy was not
  needed.
- Re-runs after a day: the unsigned bundle's archive
  (`garim-macos-arm64-unsigned-bundle`) and the signed files
  (`garim-macos-arm64-signed`) are kept one day (`retention-days: 1`).
  After that a re-run of `sign` alone, or of `hand-over` or `attach`
  alone, has nothing to download and fails at its download step. The way
  then is "Re-run all jobs": `macos-dmg` builds a new archive with a new
  hash, and `sign` signs and notarises it anew, so the four files are new
  files with new SHA-256s; a hash read from the earlier attempt is not
  used. GitHub re-runs a run only up to 30 days after it first ran
  (`platform/macos/README.md`, "Release (maintainer's Mac)"). For a draft
  that already exists, what follows is not settled here: the re-run of
  `publish` may leave a second draft, and `attach` then refuses (above);
  and `attach` uploads without `--clobber` and requires the draft to hold
  every file of the release afterwards.
  Until that is settled by a run that meets it, the releaser does not
  re-run all jobs over a draft that holds files: they stop, tell the
  maintainer what the draft holds, and the draft is removed on the
  maintainer's word first (a rehearsal's draft likewise), so that the
  new run makes its own.
- The fallback: the one-run signed form on the maintainer's Mac
  (`platform/macos/scripts/release.sh` with the two profiles and a
  notary profile; `platform/macos/README.md`, "Release (maintainer's
  Mac)") still exists and makes the same four files from the checkout at
  the tag; the Mac's keychain keeps its identity for it. Its files are
  then attached to the draft by hand.
- A signed run leaves four files in `--out`:
  - `Garim-<x.y.z>-macos-arm64.dmg`
  - `Garim-<x.y.z>-macos-arm64.dmg.sha256`
  - `Garim-<x.y.z>-macos-arm64.zip`, the update file: the stapled app,
    zipped with `ditto -c -k --keepParent`
  - `Garim-<x.y.z>-macos-arm64.zip.sha256`

  Each checksum file holds one line, `<64 hex>  <name>`, which
  `shasum -a 256 -c` verifies beside its file.
- At its end the run prints nine lines: the image's name,
  `size <n> bytes`, `sha256 <hex>`; the zip's name, `size <n> bytes`,
  `sha256 <hex>`; the two checksum files' names; and
  `signed, notarised and stapled`.
- Where the zip's SHA-256 is read in a tag's run: the nine lines are in
  the `sign` job's log, in its step "Sign, notarise and staple" (which
  calls `release.sh --sign-bundle`). The next step, "Record the update
  archive's hash", prints the same hex again as
  `Garim-<x.y.z>-macos-arm64.zip.sha256: <hex>` and sets it as the job's
  output `zip_sha256`; and it is the content of the
  `Garim-<x.y.z>-macos-arm64.zip.sha256` that `attach` puts on the
  draft. The releaser copies the hex from the line of "Record the update
  archive's hash" and sees that it equals the draft's `.zip.sha256`
  ("Check the draft before publishing", fifth command). With the
  fallback on the Mac, it is the `sha256` line under the zip's name in
  the nine lines `release.sh` printed there.
- There is no combined
  checksum file: a platform's file is attached where it is made, with a
  checksum written by the tool that made it (ADR-0003, amendment of
  2026-12-09).
- A run that fails while it hands its files over to `--out`, or is ended
  by a signal then, leaves nothing of that run there; this holds for the
  unsigned forms too. (A run that fails earlier has put nothing there.)
  The exception: a file there that is not the one the run built, or that
  the run could not read or remove. The run names each such file, and the
  next run is refused until it is deleted. Besides the existing ones, a
  run refuses when:
  - any file of the bundle carries `com.apple.quarantine` or
    `com.apple.metadata:kMDItemWhereFroms` (the bundle check, in every
    form: `check-bundle: attributes: <path> carries <name>`; a value is
    never read or printed). `sign.sh` embeds the two provisioning
    profiles by content alone, with no extended attribute (a copy made
    with `cp -X` still carries quarantine), so files downloaded with a
    browser do not bring these in;
  - the app carries a quarantine attribute (no update file is made from
    it), or the unpacked update file holds anything but `Garim.app`;
  - the developer team entry in the app is not the signing identity's
    team;
  - the update file's app or the image's app does not satisfy the update
    requirement.
- The Linux archives (`build`, x86_64 and aarch64) are built on every run
  as checks and uploaded as workflow artifacts. They are not attached to
  the draft, and `publish` does not wait for them.
- 0.1.0 releases macOS and Windows x64 (the maintainer, 2026-12-21). Its
  manifest has one table per released target, in the list's order:
  `[platforms.macos-arm64]` (the update file, the zip) and
  `[platforms.windows-x64]` (the Setup), each with `file`, `size` and
  `sha256`, the tables last. It has no `windows-arm64` table. An
  installed Garim ignores the tables it does not read.
  Whoever changes the manifest later: it takes new keys only, written
  in TOML 1.0; a key's type and meaning never change, and a change of
  shape goes through `format` and `min_reader`. An installed Garim
  ignores keys and tables it does not know (ADR-0029, amendment of
  2026-12-12). The zip's name is `[A-Za-z0-9._-]*` followed by `.zip`,
  a Setup's the same followed by `.exe` whose part before the first dot
  is no Windows device name, each at most 128 bytes;
  `scripts/update-manifest.sh` refuses any other.
- When `macos-dmg` was cancelled for want of a runner, `publish` is
  skipped and no draft is made. "Re-run failed jobs" runs both again
  without touching the tag. If a re-run of `publish` finds a draft
  already there, the check below shows whether there are now two.

## The look at the signed files

Who and when: an agent of the macOS lane, or the releaser, after `attach`
has passed and before the start before the signature. Where: a new,
empty scratch directory outside the repository, on a Mac; nothing is
installed and nothing is started.

Rules that hold throughout: every output that can carry an identity
string is masked before it is read or kept (the `Authority=`,
`TeamIdentifier=` and `origin=` lines, and any ten-character team
identifier:
`… 2>&1 | sed -E -e 's/^(Authority|TeamIdentifier|origin)=.*/\1=<masked>/' -e 's/[A-Z0-9]{10}/<id>/g'`);
an extended attribute's NAME may be listed, its value is never read; an
embedded profile is never opened and its attributes' values are never
read. Identity strings appear in this file only as `<TEAM>` and `<NAME>`.

The steps and the lines each printed are those of rehearsal 0.0.5
(2026-12-17). The command lines of steps 2, 3, 5, 7 and 8 are recorded as
they were run; those marked "(reconstructed)" do what was done there, but
their command lines were not recorded, and they are confirmed at the next
signing rehearsal. Steps 9 and 10 are described from their results;
their command lines were not recorded either.

`<v>` is the version, `<s>` the scratch directory, `<run>` the tag's run.

1. The files (reconstructed):
   `gh release download v<v> -D <s>` (the draft's four files: the image,
   the zip, the two `.sha256`); `gh run download <run> -n
   garim-macos-arm64-unsigned-dmg -D <s>/unsigned` (the same run's
   unsigned image, for step 9).
   Then the attribute names: `xattr <s>/Garim-<v>-macos-arm64.dmg` and the
   same for the zip (reconstructed). Must print: no
   `com.apple.quarantine`. (At 0.0.5: `com.apple.provenance` only.)
2. `cd <s> && shasum -a 256 -c Garim-<v>-macos-arm64.dmg.sha256` and the
   same with the zip's. Must print: `Garim-<v>-macos-arm64.dmg: OK`,
   `Garim-<v>-macos-arm64.zip: OK`.
3. The image itself:
   `codesign --verify --strict -v <s>/Garim-<v>-macos-arm64.dmg`
   must print "valid on disk" and "satisfies its Designated Requirement";
   `spctl -a -t open --context context:primary-signature -vv <s>/Garim-<v>-macos-arm64.dmg`
   must print "accepted" and `source=Notarized Developer ID` (masked as
   above: it also prints an `origin=` line);
   `xcrun stapler validate <s>/Garim-<v>-macos-arm64.dmg`
   must print "The validate action worked!".
4. Mount it read-only and out of the Finder's view (reconstructed):
   `hdiutil attach -readonly -nobrowse -mountpoint <s>/mnt <s>/Garim-<v>-macos-arm64.dmg`.
5. The app on the image:
   `codesign --verify --deep --strict -v <s>/mnt/Garim.app`: exit 0,
   "valid on disk", "satisfies its Designated Requirement";
   `spctl -a -t exec -vv <s>/mnt/Garim.app`: exit 0, "accepted",
   `source=Notarized Developer ID` (masked);
   `xcrun stapler validate <s>/mnt/Garim.app`: "The validate action
   worked!".
6. The four version strings (reconstructed; any plist reader does):
   `/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' -c 'Print :CFBundleVersion' <s>/mnt/Garim.app/Contents/Info.plist`
   and the same on the embedded extension's `Info.plist` (under
   `Contents/Library/SystemExtensions/`). Must print: the host's two
   strings equal `<v>`; the extension's two equal the `version` of
   `platform/macos/CameraExtension/VERSION` at the tag. (At 0.0.5 and 0.0.6:
   host `<v>` / `<v>`, extension 1.0.0 / 1.0.0; from 0.0.7: extension
   1.0.1 / 1.0.1.)
7. The tag's own bundle check, from a checkout at the tag:
   `platform/macos/scripts/check-bundle.sh <s>/mnt/Garim.app --manifest models/MANIFEST.toml --workspace-manifest Cargo.toml --extension-version platform/macos/CameraExtension/VERSION --i18n i18n --release --developer-team required`
   Must: exit 0. (At 0.0.5 its whole output was two notes about
   deployment targets, as for 0.0.4.) Its output is masked like the
   others before it is kept.
8. The zip's app equals the image's app:
   `ditto -x -k <s>/Garim-<v>-macos-arm64.zip <s>/zip` then
   `diff -r <s>/zip/Garim.app <s>/mnt/Garim.app`.
   Must print: nothing, exit 0.
9. Optional, done once at 0.0.5 to show what signing changed: file by
   file against the unsigned image (SHA-256 of every file of both apps;
   no symbolic link in either). Found at 0.0.5: only in the signed app,
   five files (the host's `_CodeSignature/CodeResources`,
   `Contents/CodeResources`, `Contents/embedded.provisionprofile`, and
   the extension's `_CodeSignature/CodeResources` and
   `embedded.provisionprofile`); only in the unsigned app, none;
   differing, the two `Info.plist` files (the host gains
   `GarimDeveloperTeam`; the extension's Mach service name gains the team
   prefix) and the three programs, which with the signature removed from
   scratch copies of both sides (`codesign --remove-signature`) differ
   only inside the `__LINKEDIT` segment command's `vmsize` (`otool -l`).
10. After it: `hdiutil detach <s>/mnt` (and the unsigned image's mount if
    step 9 was done); `pgrep -x Garim` prints nothing;
    `/Applications/Garim.app` and the installed extension are as they
    were (`systemextensionsctl list` shows the same version line as
    before, masked: it prints a team identifier); the scratch directory
    is removed by its literal path once the result is written down.

A step that does not print what it must stops the release there: the
start before the signature and the signing workflow are not made, the
draft stays a draft, and what was printed is reported with identities
masked. What this look does not show:
that the app starts and covers (that is "The start before the
signature"), and anything about the update path.

## The signing workflow

Once every file of the release is on the draft, and only on the
maintainer's word for that release, the signing workflow is started on
the tag:

```
gh workflow run sign-update.yml --ref v<x.y.z> -f zip_sha256=<hex> -f setup_x64_sha256=<hex>
```

`zip_sha256` is the hex of the `sha256` line under the zip's name in
`release.sh`'s nine lines: in a tag's run, read from the `sign` job as
"Where the zip's SHA-256 is read" (under "A tag's run") says; with the
fallback, from the Mac's nine lines. `setup_x64_sha256` is the hex of
`windows-setup`'s `setup-sha256` line in the tag's run, latest attempt
("Where the Setup's SHA-256 is read"); `attach`'s `setup-sha256` line
shows the same hex. The coordinator also downloads the Setup from the
draft and hashes it on the Mac (`gh release download v<x.y.z> -p
'garim-*-setup.exe'`, `shasum -a 256`): that is a cross-check and never
the input, since it hashes the draft, and a draft whose `.exe` and
`.sha256` were changed together would pass if its hash were typed in.

- Its job `check` holds no key, and no step of it both holds the token
  and runs `check-draft.sh`: "Fetch the draft" writes the tag's releases
  and downloads, by asset id, each update file (the zip, each Setup) and
  its `.sha256`; "Check the draft" checks them without the token. The
  targets are the tag's `scripts/release-targets`. It fails, and nothing
  is signed, when any of these holds:
  - the run is not on a tag;
  - the tag is not `v<workspace version>`;
  - `zip_sha256` is not 64 lower-case hex digits;
  - `setup_x64_sha256` is given and the list does not name `windows-x64`,
    or the list names it and the input is empty or not 64 lower-case hex
    digits;
  - not exactly one release carries the tag, it is not a draft, it lacks
    a file of the list, it holds a file outside the list, or it already
    has `garim-update.txt` (`check-draft.sh draft` is not `complete`);
  - for an update file (the zip, each Setup), the input, its SHA-256
    computed in the job, GitHub's digest, its `.sha256` on the draft and
    GitHub's size do not all agree (`check-draft.sh asset`).
- `sign` writes and signs `garim-update.txt` with key 1 as ADR-0026
  describes, with a table per listed target (each file's name, size and
  SHA-256 as `check` read them), and requires as many `[platforms.`
  tables as the list has lines, the manifest at most 4096 bytes, and its
  own verify with the app's key.
- `upload` checks again that exactly one release carries the tag, that it
  is the same draft, has no `garim-update.txt` and still holds every
  update file that was signed (size and digest); attaches the manifest;
  checks that this draft holds it; then, in a step without the token,
  requires `check-draft.sh draft` to say `complete-with-manifest`. The
  draft then holds seven files.
- The workflow's new `check` runs for the first time at the first tag
  that carries it: a fault there spends that version.
- `released` in the manifest is the UTC day `sign` ran: not the tag's day,
  not the day of publishing. A later re-run signs the later day.
- The listing reads the newest 100 releases: with more than 100, a tag's
  release beyond them is not seen.
- Two drafts for one tag: the workflow refuses. List the tag's releases:

  ```
  gh api 'repos/ndotcom/garim/releases?per_page=100' --jq '.[]|select(.tag_name=="v<x.y.z>")|[.id,.draft,.created_at,(.assets|length)]|@tsv'
  ```

  Then delete the draft that does not hold the release's files, by its id:
  `gh api -X DELETE repos/ndotcom/garim/releases/<id>`. This deletes that
  draft and its files and cannot be undone; it is done by the person who
  publishes, after looking at the listing, never by a script. Then start
  the workflow again.
- Two starts for one tag run one after the other. The second refuses,
  because the first attached the manifest. A third start while one waits
  cancels the waiting one (GitHub's documentation of `concurrency`).
- A run on a tag executes the workflow file of the tag's own commit. A
  fix to the workflow therefore reaches a release only through a new tag.
  A tag whose commit lacks `sign-update.yml` cannot be signed by it.
- Publishing before signing cannot be mended for that tag: once a release
  is published the workflow always refuses it ("not a draft"); a new tag
  is needed.
- The first start: GitHub's documentation says a workflow can be
  dispatched on any branch or tag through the API once it has run at
  least once. So after the pull request that adds `sign-update.yml` has
  merged, it is started once on `main`
  (`gh workflow run sign-update.yml --ref main -f zip_sha256=<64 zeros>`).
  That run fails at its first step ("dispatch this workflow on the
  release's tag"), before any job that names the environment; it signs
  nothing and is expected red. If `gh workflow run` refuses a workflow
  that has never run, the "Run workflow" button on the default branch is
  used with the same 64 zeros.
  Done on 2026-12-11 (run 48756232754: red at that first step, as
  expected); a releaser has nothing to do here.
- After a failure, see the table: start the workflow again, or use
  "Re-run all jobs". Re-running `sign` alone is not needed.

| Fails at | What it leaves | What the person does |
| --- | --- | --- |
| A refusal in `check`, a failed download included | Nothing signed or attached; `sign` and `upload` skipped | Fix the cause (delete the extra draft, correct the hex), start again |
| A hash or size mismatch | The same | Compare with the `sign` job's lines ("Where the zip's SHA-256 is read") or `windows-setup`'s `setup-sha256` line, or with the Mac's nine lines for the fallback. A wrong file on the draft is never replaced under the same version: it is a fault, and the next patch version is tagged. A mismatch is never overridden |
| `sign` (no key, verify failed) | No artifact; nothing attached | Find the cause; a fix to the workflow needs a new tag |
| `upload`, before its upload | The signed manifest only as the run's artifact (it names the zip `check` hashed); the draft unchanged | "Re-run failed jobs", or start again (signs anew). A half-uploaded `garim-update.txt` is deleted first: the re-check refuses while it exists |
| `upload`'s check after the upload | A manifest may be attached, to this draft or to another release of the tag | List the tag's releases (the command above); the person who publishes deletes the misplaced `garim-update.txt` by the asset's id from the listing (`gh api -X DELETE repos/ndotcom/garim/releases/assets/<id>`; `gh release delete-asset` is not used on a guess) or the extra draft; start again |
| A second start | Queued behind the first, then `check` refuses ("already has garim-update.txt") | Nothing |

A re-run of `sign` alone from the Actions page re-runs `upload` too but
not `check`, so `check`'s outputs may be stale; `upload`'s re-check
refuses a published draft, a draft that gained a manifest and a swapped
zip. It does not cover the date (the re-run's day) or the signed manifest
a refused upload leaves in the run's artifacts.

## The start before the signature

(ADR-0029, amendment of 2026-12-12: with no roll-back after an update,
one real start of the released bundle stands before every unattended
install. Worded by the macOS lane; entered by the coordinator; wording
to be reviewed by the maintainer. It was run in its written form at
rehearsals 0.0.6 and 0.0.7 (2026-12-21, on each draft's zip, on the
development Mac) and passed both times; what shows it is the macOS
lane's record of those two runs, not a workflow's log.)

- Who and when: the macOS lane's session, on the maintainer's word for
  that release and the coordinator's word that the Mac is free (the
  step shows Garim's window and opens the real camera); after
  `release.sh` has printed its nine lines, before the signing workflow
  is started. In a tag's run that is after `attach` and after the look
  at the signed files.
- On what: the zip whose SHA-256 is about to be given to the signing
  workflow: `shasum -a 256` of the file equals the `sha256` line the
  script printed and the `.sha256` file beside it; that same file is
  unpacked with `ditto -x -k` into a new empty scratch directory. In a
  tag's run the zip and its `.sha256` are downloaded from the draft with
  `gh release download` into a scratch directory (as in step 1 of "The
  look at the signed files"), and "the `sha256` line the script printed"
  is the `sign` job's (under "A tag's run"). Measured at rehearsal 0.0.5
  (2026-12-17): files downloaded with `gh` carried
  `com.apple.provenance` only, no quarantine attribute (names listed, no
  value read).
- Before: no Garim runs (`pgrep -x Garim` prints nothing), checked: a
  second Garim ends at the instance lock with "Garim is already
  running; this start ends" and exit 0, and the tray seen would be the
  installed one's. The installed Garim's camera extension is switched
  on and Garim holds the camera permission; if not, the step cannot
  pass and the release waits.
- The start: `open -n --stderr <log> <scratch>/Garim.app`, with the
  user's own home (the instance lock must stay the one every Garim
  uses).
- Passed when the log holds `inference state changed inference=Running`
  (a captured frame went through a detector built from this bundle's
  own runtime library and model) and no "already running" line, and the
  process started from the scratch path is still alive 15 s after that
  line; then it is quit and seen to end. The exit code proves nothing.
  Not passed: the manifest is not signed, and the release stops there.
- What the step does to the Mac: it opens the camera (whoever is in
  view is covered as in any run; nothing is stored); for those seconds
  the copy feeds the installed extension's Garim Camera (it lies
  outside `/Applications`, so it asks the system nothing and neither
  the installed Garim nor its extension is replaced); it writes nothing
  to the settings file, only the lock file every start touches.
  Afterwards the copy is unregistered from Launch Services
  (`lsregister -u <scratch>/Garim.app`; at rehearsals 0.0.6 and 0.0.7
  the scratch path was in `lsregister -dump` before and not after),
  removed by its literal path, and `open -a Garim` is seen to start the
  installed one (at 0.0.6 it did).

## Before a tag

- The camera extension has a version of its own
  (`platform/macos/CameraExtension/VERSION`, ADR-0019's amendment of
  2026-12-15): three lines, the version, the digest of what is built
  into the extension, and `profile-expires = YYYY-MM-DD`, the UTC day
  on which the extension's provisioning profile of that version's first
  release ends. An installed extension is kept across releases while
  its version stands, so its profile must outlive many releases.
  Whenever the extension's version is raised, the releaser writes the
  new profile's end into that line BEFORE the tag (the first ten
  characters of the profile's `ExpirationDate`, read from the profile
  itself before the tag, as `platform/macos/README.md` shows; the
  signing job's log line "profile for <TEAM>….camera-extension valid
  until …" confirms it afterwards). Only the maintainer holds the
  profile, and no agent reads a profile: the day is read by the
  maintainer on their Mac, and the session writes the line from the day
  they give;
  a test refuses a changed day without a changed version. The release
  script's building forms refuse, before anything is built or fetched,
  when that day is less than five years after today's UTC day ("the
  installed camera extension's profile ends on <date>: raise the
  extension's version with a new profile"), and the signing forms
  refuse an extension profile that ends before the recorded day. For
  1.0.0 and 1.0.1 the day is 2044-11-24 (the signing logs of rehearsals
  0.0.5 and 0.0.6; the profile is the same). Stated
  limits: the day is held to its shape, not to the calendar; nothing
  checks that the recorded day equals the profile's end (an earlier day
  is accepted); the form that only signs a bundle built elsewhere makes
  no five-year check (the job that built the bundle did).
  Run with the real profile: the signing forms' check of the extension
  profile's end against the recorded day (`sign.sh --host
  --extension-profile-not-before`, added by #817) ran in the `sign` job
  of rehearsals 0.0.6 and 0.0.7 (runs 50737224040 and 50743914218,
  2026-12-21), whose tags are on commits that hold #817: the log reads
  the extension profile "valid until 2044-11-24T12:33:47Z" against the
  recorded day 2044-11-24, and the job passed. A refusal has been seen
  only against fixtures. The five-year check of the building form runs
  in every manual run of `release.yml` (`macos-dmg` runs form B), so
  that half is proven before a tag.
- No release is published between the merge of the automatic update
  check (the setting 자동 업데이트, on by default) and the merge of the
  install (ADR-0029's install slices; the hold ends with the last of
  them, G9e, the unattended install): a release in between would ship
  a switch named for updating that only checks, and from the slice that
  downloads (G9b) on, a 버전 screen that speaks of installing and a
  button whose press installs nothing yet, against the maintainer's
  scope for 0.1.0 (ADR-0029, "The maintainer's word", item 2). A tag whose release stays a draft (a signing rehearsal) is
  allowed in that time. This sentence read "no tag is cut" until
  2026-12-16; `v0.0.4` was cut against it on 2026-12-15 as a draft that
  was never published, and the maintainer approved the present wording
  on 2026-12-16 ("응").
- The automatic update's rehearsal (ADR-0029, R-1) is a gate before the
  0.1.0 tag, not before the install slices merge: it needs two
  PUBLISHED rehearsal releases that already hold the whole updater (the
  first with it, the second to be updated to), each published on the
  maintainer's word, and the rows ADR-0029 and ADR-0019 owe are read on
  them. Before an install slice merges: its red teams and reviews, the
  tests against a stand-in release host and directory, and the whole
  run.
  Rows the pressed slices add to that rehearsal (2026-12-17; each is
  something no test on a stand-in can show):
  - The pressed download (G9b2): a throttled connection; the Mac put to
    sleep in the middle of a download (the 20-minute deadline's clock
    does not run during sleep: only the 60-second bound ends a
    connection that died meanwhile); a standard user, not an
    administrator; a bundle put in place by a drag in Finder. What was
    measured so far is one Mac with a custom SIP setting, an
    administrator, and a bundle put in place by `ditto`.
  - The pressed install (G9d): a real pressed install end to end on a
    notarised pair of versions: the time sealed, the first launch's
    time against the 5-second starting value, the new window in front,
    with the camera extension unchanged and changed; a reader opening
    Garim Camera before and after the hand-over; the Mac put to sleep
    while the install is sealed; how long the window is gone between
    the hand-over and the new window (nothing bounds it); a quit from
    the tray at each stage; the session ended during the swap (how long
    macOS waits at a log-out and at a shutdown, and whether the exit
    path may block for the length of a swap); the check in place
    against a CHANGED bundle (it must refuse: a false pass is possible
    until this is measured); how often an unknown reader count is met
    at a press (it leaves "ready" with no reason shown: accepted for
    now).
  - One press that fetches and installs: a pressed download that ends
    with the screen locked; one that ends moments after the lid is
    opened; whether a minimised window, and one behind another active
    application, report no focus on macOS 14 and 15; a window left
    focused on another Space.
  - The unattended update (G9e; 2026-12-19): a real unattended
    download and install end to end on a notarised pair of versions, on
    a signed bundle in `/Applications`; a Mac that sleeps inside the
    five idle minutes and inside the install; an ordinary start with
    the window closed by hand (not a start with no window); a window
    minimised, then closed from the Dock, then brought back by its Dock
    thumbnail: whether it counts as shown. A step of the system clock
    (a time correction) is taken for a wake: the five idle minutes
    start again; nothing else follows (measured 2026-12-19: one such
    step in 65 minutes). What was measured so far: one hidden run of 65
    minutes on the development Mac (largest gap between passes 533 ms;
    readers known and zero in 7805 of 7807 passes).
  - The set-up at rest (ADR-0012, `requests_at_rest`): a read of the
    camera extension's state forced during a swap (the driver's reads
    go on by timers; whether one that lands during the swap is harmless
    is not known); an install behind an extension entry that awaits
    approval; how often a press meets a run that is never at rest. One
    row waits for a case that shows itself, since nothing known makes
    the system stay silent on an activation at will: an activation that
    reached its cap unanswered, with the system's list of extensions
    before and after a restart of Garim (a log of a real cap would do).
- A person's look at the real screen is a gate before the release that
  first carries an unattended update (decided by the coordinator on
  2026-12-17; ADR-0029's amendment of that day; slice G9c2). Sitting at
  the Mac, not by remote control (a remote view drops frames), a person
  watches a start with no window after a REAL unattended update (so
  this gate can be passed only once the slices that install exist),
  five times
  with the system's "Reduce motion" off and five times with it on, and
  again on a Mac that is busy: nothing of Garim's appears on screen, not
  a frame, a shadow or a title bar for an instant, and the application
  in front keeps the front. Why a person and not an instrument: the
  start was measured on the development Mac on 2026-12-17 (twelve
  recorded starts with no pixel of Garim's; the front never taken in
  twenty-four; all of a scratch build held one or two seconds before
  its window was made, not installed and not following a real update),
  but the screen capture was not shown to see a Garim window standing
  for less than about 0.3 s, and the window list, which caught opaque
  windows of about 70 ms, cannot see a clear one: so no instrument used
  can show that nothing of the clear window is on screen for an
  instant, which is where a flash would be. The same person also
  watches, as often, a start with no window that has something to tell
  in its first pass (for example the camera's set-up needs the user, so
  the window is shown at once): the window appears once, without a
  flash before it. Nobody measured that case: the decision to hide
  switches the window's animation off and the showing in the same pass
  switches it on again, and whether a fade-out and a showing are seen
  in that instant is not known. A flash seen at this look stops the
  release and goes back to the slice.
- The default backgrounds' terms and wording are reviewed by
  `license-auditor` before they are committed (ADR-0031), so no gate
  before a tag remains for them.
- A manual run of `release.yml` on the commit to be tagged is green
  whole. It publishes nothing: `publish` does not run in a manual run.
  Nothing proves `sign-update.yml` before a tag: its `sign` gets the key
  only in a run on a `v*` tag, so the first rehearsal tag after it was
  added is its first real run.
- A failed `windows-setup`, `release-files` or `macos-dmg` stops the
  release; a red Linux `build` row does not and is a fault to find. The
  manual run before the tag must still be green whole.
- The read of CI's ARM64 job. The ARM64 Setup is not released in 0.1.0
  and not built by `release.yml`; `ci.yml`'s job
  `installer (windows-11-arm)` builds and tests it on every push to
  `main` (a test pins its row, its name and its failing step). For the
  commit to be tagged the releaser (the coordinator) runs
  `gh run list --workflow ci.yml --commit <sha> --event push --json databaseId,status,conclusion`,
  then `gh run view <id> --json jobs --jq '.jobs[] | select(.name == "installer (windows-11-arm)") | [.name, .status, .conclusion] | @tsv'`.
  The read waits until that job's `status` is `completed`; an empty
  conclusion is "not finished", never a result.
  - `success`: recorded with the run's id.
  - `failure`, `skipped`, or no line printed (the row or the name
    changed, or the job never started): told to the maintainer with the
    run's id. It stops nothing by machine (the maintainer, 2026-12-21:
    the ARM64 leg "stays built and tested and does not stop a release");
    it is a fault to find before the next tag.
  - `cancelled` (a newer push to `main` cancelled the run, since `ci.yml`
    cancels a ref's run in progress, or the job ran out of its 90
    minutes): the run is re-run ONCE (`gh run rerun <id>`; a re-run keeps
    the run's commit), and only when
    `gh run list --workflow ci.yml --branch main --status in_progress`
    and `--status queued` both print nothing; then read again. A second
    `cancelled` is told to the maintainer and not re-run again. That a
    re-run of an older run may cancel a newer run of `main` in the same
    concurrency group is not measured; it is why the re-run waits for a
    quiet `main`.
  - No push run at this commit: there is nothing to re-run (`ci.yml` has
    no `workflow_dispatch` and no schedule); reported to the maintainer
    as "no CI run at this commit". For a rehearsal's branch commit whose
    only change from its `main` parent is the version files, the parent's
    run is read and recorded instead, with the limit said: that run did
    not build the version change.
  What CI's leg does not do that a release job would: it has no check
  that its Rust builds for ARM64, it uses shared caches and actions named
  by moving tags, it builds with `-D warnings`, and it fails without
  Arm64X only on `main`.
- No Windows Setup is published or handed to anyone before the
  installer's class-id guard is on `main` (#885, merged in 0e05403a) and
  every delete the installer and the uninstaller make has been listed and
  reviewed.
- A row that fails on a tag is started again only when it never ran (no
  runner took it) or the runner is known to be the cause; a row that ran
  and failed is a fault to find.
- No Windows Setup is published before the maintainer has seen the
  release run's install-and-start lines for its bytes, the look
  workflow's capture (design L; not yet on main) (or the record that a
  hosted runner cannot show a window), and Microsoft's documented
  behaviour for an unsigned, downloaded Setup under SmartScreen and Smart
  App Control, cited. Anything seen in a guest before publication is
  shown as an experiment, with its conditions. The browser's warning,
  SmartScreen and Smart App Control are seen on the published file from
  the public address before the release is announced. On an ARM64 guest
  they are seen up to Setup's refusal of the machine. The full run on an
  x64 PC is the maintainer's, later. (The first Windows release is
  unsigned: the maintainer, 2026-12-21. Wording to be reviewed by the
  maintainer.)
- For a release that carries a Windows Setup: the last run of
  `runtime-rule.yml` on `main`, scheduled or by hand, is green and younger
  than 8 days. A schedule GitHub
  disabled after 60 days without activity in the repository is enabled
  again (Actions, the workflow, "Enable workflow") and run by hand.
- If the release changes anything the host and the camera extension
  exchange (the ring's header or layout, the status and settings
  messages, a pixel format), it does not rely on an older installed
  extension working with the new host: a Garim that does not run from
  `/Applications/Garim.app` keeps the installed extension for as long
  as its user leaves it there (ADR-0012's amendment of 2026-12-21), and
  a user who approves the new extension late runs the same pairing
  meanwhile. Such a release either keeps the old format readable by the
  new host or makes the new host refuse an extension of the older
  format and say so; that is decided in the release's ADR before the
  tag.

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

Run by whoever publishes, after the signing workflow has attached
`garim-update.txt` and before the draft is published:

```
gh api 'repos/ndotcom/garim/releases?per_page=100' --jq '[.[]|select(.tag_name=="v<x.y.z>")]|length'
gh api 'repos/ndotcom/garim/releases?per_page=100' --jq '.[]|select(.tag_name=="v<x.y.z>")|.assets[]|[.name,.size,(.digest|ltrimstr("sha256:"))]|@tsv'
gh release download v<x.y.z> -p garim-update.txt -O - | tail -n +5
gh release download v<x.y.z> -p '*.dmg.sha256' -O -
gh release download v<x.y.z> -p '*.zip.sha256' -O -
gh release download v<x.y.z> -p '*.exe.sha256' -O -
```

- The first command prints 1: exactly one release carries the tag.
- The second lists seven files, each with its size and GitHub's SHA-256.
  Their names are exactly `garim-update.txt`,
  `Garim-<x.y.z>-macos-arm64.dmg`, `Garim-<x.y.z>-macos-arm64.dmg.sha256`,
  `Garim-<x.y.z>-macos-arm64.zip`,
  `Garim-<x.y.z>-macos-arm64.zip.sha256`,
  `garim-<x.y.z>-windows-x64-setup.exe` and
  `garim-<x.y.z>-windows-x64-setup.exe.sha256` (`check-draft.sh names
  <x.y.z> scripts/release-targets` prints the six besides the manifest;
  the signing workflow's last step required `check-draft.sh draft` to
  say `complete-with-manifest`).
- The image: its hex in the second command equals the `sha256` line under
  the image's name that `release.sh` printed (in a tag's run, in the
  `sign` job's log; with the fallback, on the Mac), and the hex the
  fourth command prints.
- The zip: three values are equal.
  1. The hex of the `sha256` line under the zip's name that `release.sh`
     printed (in a tag's run, read as "Where the zip's SHA-256 is read"
     under "A tag's run" says). It is also the hex the fifth command
     prints.
  2. `sha256` under `[platforms.macos-arm64]` in the signed manifest.
     The third command prints the manifest, which holds one table for
     each target of `scripts/release-targets`:
     `[platforms.macos-arm64]` and `[platforms.windows-x64]`.
  3. The zip's hex in the second command.

  In that table, `file` is the zip's name, `size` equals the zip's size
  in the second command and in `release.sh`'s `size <n> bytes` line
  under the zip's name (in a tag's run, in the `sign` job's log), and
  `version` is `<x.y.z>`.
- The Setup: five values are equal.
  1. The hex of `windows-setup`'s `setup-sha256` line in the tag's run
     ("Where the Setup's SHA-256 is read").
  2. The hex of `attach`'s `setup-sha256` line.
  3. `sha256` under `[platforms.windows-x64]` in the signed manifest
     (third command), whose `file` is the Setup's name and `size` its
     size in the second command.
  4. The Setup's hex in the second command (GitHub's digest).
  5. The hex the sixth command prints.

  The Setup downloaded from the draft and hashed on the Mac is a
  cross-check of these, never their source.
- The read of CI's ARM64 job ("Before a tag") is repeated for the tagged
  commit and its result is shown with the rest.
- The look workflow's capture or record (design L; not yet on main) is
  shown with the rest.
- `--paginate` is not used: `length` would then be counted per page.

Why: the app reads `releases/latest/download/garim-update.txt` (ADR-0026),
and the manifest names the file Garim installs (ADR-0029). A release
published without its files, or with a manifest naming other bytes, tells
every app of a version it cannot install. The draft is published only on
the maintainer's word, after what is published has been shown to them.

## After publication, if what is seen differs

If what is seen on the published release differs from what was shown
before it was published (the browser's warning, SmartScreen or Smart App
Control on the published Setup, or anything else), each of these is the
maintainer's decision at that moment:

1. Correct the release page's text.
2. Set the release back to a draft. Both systems' files then leave public
   view, and `releases/latest` serves "the most recent non-prerelease,
   non-draft release, sorted by `created_at`" (GitHub's REST
   documentation), so the macOS update is not offered either: Garim reads
   `releases/latest/download/garim-update.txt`, a path GitHub's page does
   not define separately.
3. Delete the Windows Setup asset by its id: an installed Windows Garim
   then meets a failed download (`DownloadError::Fetch` with an HTTP
   status), macOS is untouched, and the retries follow ADR-0029.
4. Publish the next patch version: the only way to replace bytes, since
   a tag is never moved.

## The licence page's check

Every job that makes `THIRD_PARTY_LICENSES.html` (`release.yml`'s `build`,
`windows-setup` and `macos-dmg`; CI's Windows installer job) runs
`scripts/check_licence_page.py` on the page right after it. The page lists
the same crates and texts in every job: the dependencies of all six targets,
the crates that only the macOS package contains included. The check reads the page
offline and fails unless:

- each of the two crate versions `about.toml` clarifies (`dpi`,
  `minisign-verify`) is listed under a text that holds its copyright line;
- no crate is listed under the bare standard text of a licence that calls for
  a copyright line of the project's own (MIT, MIT-0, 0BSD, BSD-2-Clause,
  BSD-3-Clause, ISC, Zlib, OFL-1.1), except the thirteen versions the script
  lists with their reasons in two lists (eight with no notice to carry or in
  no package; five whose notice is in their repository and is given in the
  page's note); a listed version that no longer needs the exception fails too;
- the page's two notes are there, the second naming exactly the five versions
  of the script's second list, and every crate has its authors line.

Making the page needs no request whose failure can change this check. (Until
#986 cargo-about fetched `LICENSE.txt` for the crates of madsmtm/objc2 at
build time, and the host's failed answers (503 in the two logs that were
read) failed this check three times in a day.) One fetch remains, read in cargo-about 0.9.3's source and not part of
Garim's configuration: its built-in `rustls` workaround (`workarounds` in
`about.toml`) asks raw.githubusercontent.com for three licence files of
`rustls`. That fetch cannot fail this check: `rustls`'s package ships the
same three files (`LICENSE-APACHE`, `LICENSE-ISC`, `LICENSE-MIT`), which
cargo-about reads from the package when the fetch fails (it logs that at
debug level only), and none of them is a bare standard text.

When `Cargo.lock` moves a listed crate to another version, the check fails
and names it: look at the new version's package (does it ship its licence
text, with its copyright line?), then update the script's lists and what
goes with them together: `about.toml` for a clarified crate; the note in
`about.hbs` for a version of the second list (the script builds the note it
expects from that list, and a unit test compares it with the template).
When cargo-about's pin changes, a convention test fails until the script's
hashes of the standard texts have been derived again for the new version
(the recipe is in `scripts/fixtures/licence-texts/SOURCE.md`).
A licence added to `about.toml`'s `accepted` has to be placed in one of the
script's two tables; a convention test says so.

### NOTICE files

The licence page carries licence texts, not `NOTICE` files. Apache-2.0 (section
4(d)) asks that the attribution notices of a `NOTICE` file a work ships go with
its distribution. `scripts/check_notice_files.py` watches for one: it asks
`cargo metadata` for every package the lock resolves (every target, so also
crates that are in no package) and fails unless the files at a package's top
level whose name starts with "notice" (in any letter case) are exactly those the
script lists with a reason. Today that is one file, `cfg_aliases` 0.2.2's
`NOTICES.md`, an MIT text that is on the licence page already. Files below a
package's top level, and names that only contain the word, are outside the
watch.

It runs in CI's `rustfmt` job, on every pull request and every push to main.
That job has no cache, so the step fetches about 500 crate files each time: a
red `rustfmt` job can mean a new notice file or that crates.io could not be
reached. When it names a new file: read it; if it holds attribution notices of
an Apache-2.0 work that Garim ships, the licence page has to carry them, which
is decided with the licence auditor when the first such file appears; then add
the file to the script's list with the reason. A version bump of a listed crate
fails too, until the list names the new version.

A tag on a branch that has no pull request (a signing rehearsal's version
commit) runs no CI, so nothing checks that commit's lock. That its third-party
crates are main's rests on the procedure: the version commit changes only the
versions of Garim's own crates, and whoever tags reads that diff.

## Pinned actions

Every action in `release.yml` and `sign-update.yml` is named by commit with its version in a
comment; a test holds that. Dependabot's monthly `github-actions` updates
move the pins. `ci.yml` and `runtime-rule.yml` are not pinned this way yet.
