# Releasing Garim

What a release is made of and in which order. The macOS side (signing,
notarising, the disk image) is `platform/macos/README.md`; the update check
is ADR-0026. This file holds what ties them together. It grows as the
Windows rows and the published-file check land.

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
   does not hold:
   - the environment hands the key to a dispatch on a tag;
   - the job token, with `contents: write`, lists a draft, downloads a
     draft's file by its id (if `gh api` does not follow the download's
     redirect, the hash comparison refuses; the line for the fix is
     `gh release download --repo "$GITHUB_REPOSITORY" "$GITHUB_REF_NAME"
     -p "$name" -D "$RUNNER_TEMP"`), and `gh release upload` finds the
     draft by its tag;
   - an asset's `state` is `uploaded` as soon as `gh release upload`
     returns, and `gh release upload` without `--clobber` refuses a name
     that exists (not relied on: the re-check refuses first);
   - the pinned release action makes a draft with no file, and what it
     does on a re-run when a draft exists;
   - a re-run of one job reuses the earlier attempt's `needs` outputs and
     can read its artifact, and a half-uploaded asset's state;
   - `actionlint` runs shellcheck on the `run:` blocks.
5. The update rehearsal of ADR-0029 ("How the rehearsal is done", R-1)
   publishes two 0.0.x releases, each only on the maintainer's word for
   that release, after what goes out has been shown to them (the check
   before publishing, below). A signing rehearsal's draft that is not one
   of those releases is removed after its report.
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
their names and dates only). Not verified until the first run that uses
them: that the values are right, and that the notary key's role is
enough.

## A tag's run

`tag check` stops everything when the tag is not `v<workspace version>`.
`publish` needs `macos-dmg`: if the disk image was not built, no draft is
made. The draft has generated notes; the run's last job attaches the four
macOS files to it.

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
    environment: it uploads the four files to the tag's one draft and
    reads the release back (still a draft, exactly those four names).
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
  re-run until the partly uploaded files are deleted from the draft by
  hand; a re-run of `publish` can leave two drafts, and `attach`
  refuses then: delete the extra draft. If an archive downloaded inside
  a job carries a quarantine attribute, `release.sh` refuses it with
  that sentence (not measured before the first run; the agreed remedy is
  in the scripts, not here).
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
- The Linux archives (`build`, x86_64 and aarch64) and the Windows setup
  programs (`windows-setup`, x64 and ARM64; built with the installer's
  device tests run on the very file uploaded; not Authenticode-signed) are
  built on every run as checks and uploaded as workflow artifacts. They
  are not attached to the draft, and `publish` does not wait for them.
- 0.1.0 is macOS only (the maintainer, 2026-12-09; `docs/roadmap.md`,
  section 9). It publishes the disk image, and its manifest names the
  update file in the table `[platforms.macos-arm64]` (`file`, `size`,
  `sha256`), the table last. An installed Garim that does not read that
  table ignores it and only tells of the version.
  Whoever changes the manifest later: it takes new keys only, written
  in TOML 1.0; a key's type and meaning never change, and a change of
  shape goes through `format` and `min_reader`. An installed Garim
  ignores keys and tables it does not know (ADR-0029, amendment of
  2026-12-12). The file's name is `[A-Za-z0-9._-]*` followed by `.zip`,
  at most 128 bytes; `scripts/update-manifest.sh` refuses any other.
- When `macos-dmg` was cancelled for want of a runner, `publish` is
  skipped and no draft is made. "Re-run failed jobs" runs both again
  without touching the tag. If a re-run of `publish` finds a draft
  already there, the check below shows whether there are now two.

## The signing workflow

Once the four files are on the draft, and only on the maintainer's word
for that release, the signing workflow is started on the tag:

```
gh workflow run sign-update.yml --ref v<x.y.z> -f zip_sha256=<hex>
```

`<hex>` is the hex of the `sha256` line under the zip's name in
`release.sh`'s nine lines.

- Its job `check` holds no key. It fails, and nothing is signed, when any
  of these holds:
  - the run is not on a tag;
  - the tag is not `v<workspace version>`;
  - the input is not 64 lower-case hex digits;
  - not exactly one release carries the tag;
  - that release is not a draft;
  - the draft already has `garim-update.txt`;
  - the draft has no `Garim-<x.y.z>-macos-arm64.zip`;
  - the zip, downloaded and hashed in the job, does not have the input's
    SHA-256, GitHub's digest and GitHub's size.
- `sign` writes and signs `garim-update.txt` with key 1 as ADR-0026
  describes, with the zip's name, size and SHA-256.
- `upload` checks again that exactly one release carries the tag, that it
  is the same draft, has no `garim-update.txt` and still holds the zip
  that was signed; attaches the manifest; then checks that this draft
  holds it. The draft then holds five files.
- `released` in the manifest is the UTC day `sign` ran: not the tag's day,
  not the day of publishing. A later re-run signs the later day.
- The listing reads the newest 100 releases: with more than 100, a tag's
  release beyond them is not seen.
- Two drafts for one tag: the workflow refuses. List the tag's releases:

  ```
  gh api 'repos/ndotcom/garim/releases?per_page=100' --jq '.[]|select(.tag_name=="v<x.y.z>")|[.id,.draft,.created_at,(.assets|length)]|@tsv'
  ```

  Then delete the draft that does not hold the four files, by its id:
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
- After a failure, see the table: start the workflow again, or use
  "Re-run all jobs". Re-running `sign` alone is not needed.

| Fails at | What it leaves | What the person does |
| --- | --- | --- |
| A refusal in `check`, a failed download included | Nothing signed or attached; `sign` and `upload` skipped | Fix the cause (attach the zip, delete the extra draft, correct the hex), start again |
| A hash or size mismatch | The same | Compare with the Mac's nine lines; if the draft's zip is wrong, delete it, attach the right file, start again. A mismatch is never overridden |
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
to be reviewed by the maintainer. Not yet run: its first run is at the
first rehearsal.)

- Who and when: the macOS lane's session, on the maintainer's word for
  that release and the coordinator's word that the Mac is free (the
  step shows Garim's window and opens the real camera); after
  `release.sh` has printed its nine lines, before the signing workflow
  is started.
- On what: the zip whose SHA-256 is about to be given to the signing
  workflow: `shasum -a 256` of the file equals the `sha256` line the
  script printed and the `.sha256` file beside it; that same file is
  unpacked with `ditto -x -k` into a new empty scratch directory.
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
  (`lsregister -u <scratch>/Garim.app`; that this undoes the
  registration is to be seen at the step's first run), removed by its
  literal path, and `open -a Garim` is seen to start the installed one.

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
  until …" confirms it afterwards);
  a test refuses a changed day without a changed version. The release
  script's building forms refuse, before anything is built or fetched,
  when that day is less than five years after today's UTC day ("the
  installed camera extension's profile ends on <date>: raise the
  extension's version with a new profile"), and the signing forms
  refuse an extension profile that ends before the recorded day. For
  1.0.0 the day is 2044-11-24 (rehearsal 0.0.5's signing log). Stated
  limits: the day is held to its shape, not to the calendar; nothing
  checks that the recorded day equals the profile's end (an earlier day
  is accepted); the form that only signs a bundle built elsewhere makes
  no five-year check (the job that built the bundle did).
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
- No tag is cut until the licence of the default background photographs
  that are compiled into the binary has been read at its source: the
  archived Unsplash licence page of 2017-05-02
  (`web.archive.org/web/20170502220910/https://unsplash.com/license`) is
  read and quoted in `assets/backgrounds/photos/SOURCES.md`, and the
  review state on Wikimedia Commons of each compiled-in Unsplash copy is
  read again and entered there with the date. Until then the record says
  that those copies do not meet its own rule as written (no capture shows
  licence wording on a photo's page; the licence of that time is attested
  only by Commons' `Unsplash` template). `living-room.jpg` went out in the
  0.0.x rehearsal tags under the same gap. (The license-auditor's
  condition on the picker's first slice, 2026-12-12; entered by the
  coordinator.)
- A manual run of `release.yml` on the commit to be tagged is green
  whole. It publishes nothing: `publish` does not run in a manual run.
  Nothing proves `sign-update.yml` before a tag: its `sign` gets the key
  only in a run on a `v*` tag, so the first rehearsal tag after it was
  added is its first real run.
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

Run by whoever publishes, after the signing workflow has attached
`garim-update.txt` and before the draft is published:

```
gh api 'repos/ndotcom/garim/releases?per_page=100' --jq '[.[]|select(.tag_name=="v<x.y.z>")]|length'
gh api 'repos/ndotcom/garim/releases?per_page=100' --jq '.[]|select(.tag_name=="v<x.y.z>")|.assets[]|[.name,.size,(.digest|ltrimstr("sha256:"))]|@tsv'
gh release download v<x.y.z> -p garim-update.txt -O - | tail -n +5
gh release download v<x.y.z> -p '*.dmg.sha256' -O -
gh release download v<x.y.z> -p '*.zip.sha256' -O -
```

- The first command prints 1: exactly one release carries the tag.
- The second lists five files, each with its size and GitHub's SHA-256.
  Their names are exactly `garim-update.txt`,
  `Garim-<x.y.z>-macos-arm64.dmg`, `Garim-<x.y.z>-macos-arm64.dmg.sha256`,
  `Garim-<x.y.z>-macos-arm64.zip` and
  `Garim-<x.y.z>-macos-arm64.zip.sha256`.
- The image: its hex in the second command equals the `sha256` line under
  the image's name that `release.sh` printed, and the hex the fourth
  command prints.
- The zip: three values are equal.
  1. The hex of the `sha256` line under the zip's name that `release.sh`
     printed. It is also the hex the fifth command prints.
  2. `sha256` in the signed manifest. The third command prints the
     manifest, which ends with `[platforms.macos-arm64]`.
  3. The zip's hex in the second command.

  In the manifest, `file` is the zip's name, `size` equals the zip's size
  in the second command and in `release.sh`'s `size <n> bytes` line, and
  `version` is `<x.y.z>`.
- `--paginate` is not used: `length` would then be counted per page.

Why: the app reads `releases/latest/download/garim-update.txt` (ADR-0026),
and the manifest names the file Garim installs (ADR-0029). A release
published without its files, or with a manifest naming other bytes, tells
every app of a version it cannot install. The draft is published only on
the maintainer's word, after what is published has been shown to them.

## Pinned actions

Every action in `release.yml` and `sign-update.yml` is named by commit with its version in a
comment; a test holds that. Dependabot's monthly `github-actions` updates
move the pins. `ci.yml` and `runtime-rule.yml` are not pinned this way yet.
