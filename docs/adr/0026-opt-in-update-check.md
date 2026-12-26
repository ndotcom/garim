---
status: "accepted"
date: 2026-12-08
decision-makers: [maintainer (release arrangements delegated to the coordinator, 2026-12-08)]
consulted: [research note updater-precedents-2026-12-08 (~/.garim-notes), ADR-0003, ADR-0007, ADR-0010, ADR-0014, privacy-invariants.md, rust.md, ui-spec.md section 7.1, red team of this ADR (2026-12-08)]
informed: [contributors]
---

> **Amended by ADR-0029 (2026-12-11) as built on 2026-12-13:** on macOS
> Garim also checks by itself, about once a day, while the setting
> 자동 업데이트 is on (on by default). "Never checks by itself" below is
> true of Windows and Linux, and of macOS with the setting off. Nothing
> is downloaded or installed until ADR-0029's install is built.

# A manual update check that only tells: one signed file from GitHub Releases, and the releases page opened by the user

## Context and Problem Statement

Invariant 3 allows one networked feature, an opt-in update check with minisign-verified metadata;
ADR-0003 named it and ADR-0007 deferred its crates. Release 0.1.0 is being prepared (roadmap,
2026-12-08), so what the check does, sends and trusts, and its crates, are fixed here first.

## Decision Drivers

- Invariant 3, ADR-0010: IP only in `garim-app`'s `updater`, on the user's act; no version, system or id.
- A forged answer leads only to Garim's releases page; no `deny.toml` change; network bytes are fuzzed.
- macOS replaces the extension only by its activation request; SmartScreen should see the installer.

## Considered Options

1. (a) No update check in 0.1.0.
2. (b) A manual check that tells: one signed file; Garim opens a constant releases page.
3. (c) Download and install (Sparkle 2, WinSparkle, Tauri's updater).
4. (d) Check and tell from the GitHub REST API (KeePassXC).
5. (e) (b) with `reqwest` or platform TLS (`native-tls`) instead of `ureq` with rustls.
6. (f) (b), opening the tag's page built from the verified version instead of the constant page.
7. (g) Key custody: signed automatically by the release workflow, the key a GitHub Actions secret.
8. (h) Key custody: an offline, password-protected key; the maintainer signs each release.
9. (i) Key custody: an unencrypted signing key in a named place on the Mac, signed with by agents.
10. (j) (b) plus an automatic weekly check behind a setting.

## Decision Outcome

Chosen option: "(b)" with custody "(g)": the smallest thing that tells a user of a fix, runs nothing
fetched, sends nothing without a press, and leaves the extension's replacement to macOS's own path; (g)
because the maintainer asked "서명 그냥 자동으로 못해?" (2026-12-08) and, for this scope only, it is
proportionate (below). Both are approved by the maintainer on 2026-12-08: the manual press ("응"), and
automatic signing from a CI secret as written here (asked "may the key be kept as a CI secret and the
file be signed automatically at each release?": "응").

**Scope.** Garim never downloads or installs an update and never checks by itself. About's 버전 row has
one button, 지금 확인 ("Check now"); a press makes one check. A newer verified version is shown with a
control (in the window a link row that shows its destination, `docs/ui-spec.md` 7.1) handing the constant `https://github.com/ndotcom/garim/releases/latest` to the browser; nothing
is built from input or taken from the file (cost: a release landing before the click shows a still
newer page, harmless). So a forged manifest can only make Garim say a newer version exists and offer
the real releases page; a replayed old one can hide an update. Linux shows the address as plain text.

**Consent.** The maintainer approved on 2026-12-08, asked "with automatic checks off, may one press of
'Check now' make one check?": "응". Beside the button stands: "누르면 GitHub에 새 버전이 있는지 한 번
물어봐요. 이때 GitHub와 인증서를 확인해 주는 곳은 이 컴퓨터의 IP 주소를, 네트워크의 이름 서버는 어느
사이트를 묻는지를 알 수 있어요." (English: "Pressing this asks GitHub once whether a newer version
exists. GitHub and the services that vouch for its certificate can see this computer's IP address, and
the network's name service can see which site is asked.") Results: "최신 버전이에요" ("You have the latest
version"), "새 버전이 나왔어요: <x.y.z> (<date>)" ("A new version is available: <x.y.z> (<date>)") with "릴리스 페이지 열기"
("Open the releases page") [2026-12-27: the row's name is "릴리스 페이지" ("Releases page") since #985; the
English name was cut at the window's width], "확인하지 못했어요" ("Could not check"). (All wording to be reviewed by
the maintainer.) Every attempt passes one function, `may_check(trigger) -> bool`, true only for a press.

**What a check reveals.** One HTTPS GET (rustls, platform verifier) of
`https://github.com/ndotcom/garim/releases/latest/download/garim-update.txt` ("latest" excludes drafts
and pre-releases), `User-Agent: Garim` as KeePassXC's HIBP client does "to minimize the amount of
information we expose", plus `Host` and `Accept`; no cookie, query, id, or proxy from the environment
(`ureq`'s default reads `ALL_PROXY`/`HTTPS_PROXY`, `config.rs:1073`; the code sets none). GitHub and
its download host learn the IP address and time; the DNS resolver sees the host names; on Windows and macOS the system's verifier
may fetch revocation data online (`rustls-platform-verifier` 0.7.1 `src/verification/windows.rs:464`)
and, on macOS, root certificates too (`apple.rs:186-187`: "does not currently limit revocation from
fetching information online, or prevent the downloading of root CAs"), so a certificate authority
learns the address, through the system's proxy; on Linux the verifier reads the system's certificate
store (`rustls-native-certs`). Redirects: up to 5, followed by Garim, only with scheme `https` to a host
that is exactly `github.com` or ends in `.githubusercontent.com` at a label boundary (GitHub has moved
its asset host before; the file is signed). Timeout 30 s, own thread. Any failure: "확인하지 못했어요", the error kind in the log,
never the body, no retry. [2026-12-27, #993: two failures have a sentence of their own. Where the reader
refuses a release file WHOSE SIGNATURE VERIFIED because its `format` is not the one this Garim reads, or
because `min_reader` is above the running version, the Version screen says that this Garim is too old to
read the update details and shows the releases row ("이 가림은 업데이트 정보를 읽기에는 너무 오래됐어요.
릴리스 페이지를 확인해 주세요." / "This Garim is too old to read the update details. See the releases
page."; wording to be reviewed by the maintainer). It names no version and no date and does not say that
a newer version exists: the file was not read. Every other failure stays "확인하지 못했어요" with no row;
nothing changes in when a check runs, what is requested, what is logged or what a failed check owes. It
leans on the practice this ADR and ADR-0029 fix: the release file stays at this address and name, and a
change of its shape goes through `format` and `min_reader`. Stated limits: a signed file with a missing
or wrongly typed `format` (a release mistake) reads as "too old" too; so does any build whose version is
below `min_reader` (a CI build of 0.0.0).]

**The file.** `garim-update.txt`: its first four lines are a minisign signature (Ed25519 `.minisig`
form; `minisign-verify` 0.3.0 did not read minisign 2's `.minisig2`, and 0.3.2, taken on 2026-12-14, reads it but refuses a signature whose scheme is not the key's, see the note at the end of this section); everything after the fourth line feed
is the signed manifest in TOML (`toml` is already a `garim-app` dependency): `format = 1`,
`version = "0.1.1"`, `released` (a date, shown with the version), `min_reader = "0.1.0"`. In order, each
failure ending as "could not check":
1. At most 4 KiB is read, a longer body refused: a parse bound from the format, not a tuned number (the
   signature block is under 400 bytes, the four fields under 200). Mullvad bounds its metadata too (note).
2. Split at the fourth line feed; nothing parsed. 3. `Signature::decode`, then `PublicKey::verify(manifest,
   sig, allow_legacy = false)` with each of the two compiled-in keys, either accepted.
4. Only then parse; unknown keys ignored; `format` must be 1; a version is three decimal `u32` fields, no
   sign, no leading zero (except `0`), nothing after the third. 5. Running version at least `min_reader`
   (a running development build `x.y.z-dev` counts as `x.y.z` here, so it reads its own release's file).
   [2026-12-27, #993: the refusals of items 4's `format` and 5 end in the sentence above, not in "could
   not check".]
6. "Newer" only when `version` is strictly above the running one, field by field; a running pre-release
   `x.y.z-anything` counts as below `x.y.z`.
No expiry and no counter of seen versions (the note recommends skipping both): a replay can only hide an
update, as dropping the request can (TUF 5.3's threats, accepted). The key signs nothing else.

**Keys: signed automatically in the release workflow.** minisign 2.0.0 is pinned
(`minisign-2.0.0-linux.tar.gz`, SHA-256 `4bd0249e44dd9859f90da0b01eff8b837b34f3986bc77db35310ad370790e14f`,
tag object `7fa5ae2`, commit `418af7b`). Its README (at `3bbc582`): "Minisign 0.12 and earlier can't
verify signatures made with this key pair. If your users have not upgraded yet, create an Ed25519 key pair instead:
`minisign -G -E`"; its release notes: "`-E` picks the Ed25519 key when you have both". Plain `-G` now
makes an SLH-DSA key (`.minisig2`), which `minisign-verify` 0.3.0 could not read, so both keys are made with `-E`.
(Note of 2026-12-14: `minisign-verify` 0.3.2, in both lock files since #725 and #726, verifies SLH-DSA too. Nothing changes for Garim: both embedded keys are Ed25519; `PublicKey::verify` refuses first when the key and the signature differ on being SLH-DSA (`src/lib.rs` l.408-412 of the published 0.3.2 archive, whose hash is the lock file's checksum), and Garim calls it with `allow_legacy` false. The crate has no dependency and no feature. A well-formed signature of that scheme (7,856 bytes, 10,488 characters of base64) is refused earlier still, by the reader's limit of 4,096 characters on the signature's body; a test pins both refusals, #739.)
The signing step names the key file with `-s` and so cannot take `-E`: 2.0.0 refuses it ("-E can only
be used with -G, or with -S, -R and -C without -s", `src/minisign.c` L1175); the Ed25519 key file makes
an Ed25519 `.minisig` by itself. One job, `sign`, writes the manifest, runs
`minisign -S -s key -m garim-update.toml -t "garim-update <version>"`, then verifies with the app's
rules, `minisign -V -H -p garim-update-1.pub -m garim-update.toml -x garim-update.toml.minisig` (`-H`
refuses a legacy signature, L1110), joins the two into `garim-update.txt` and uploads it. The key is
the secret `GARIM_UPDATE_KEY` of a GitHub environment `release`, holding only the key's base64 line, made
without a password (`-W`). The precedents disagree on a password: Tauri's guide makes it optional,
GoReleaser keeps a passphrase as a second secret. Garim takes none, because a password stored as a
second secret beside the key would guard nothing more. The step rebuilds the key file with
`printf 'untrusted comment: garim\n%s\n' "$GARIM_UPDATE_KEY" > key` (minisign discards the first line
and parses the second; a file holding only the secret fails with "Error while loading the secret key
file", `src/minisign.c` L512-523), removes it in the same step, and never prints it.

Preconditions, in this order, before any secret exists:
1. Coordinator (a worker writes it): `release.yml` gets a separate job `sign`, the only one naming the
   environment `release`; no third-party action in it; every action in the workflow pinned by commit
   SHA; no `workflow_dispatch` path reaches `sign`; its stale comments are rewritten. (As built: the
   job writes `released` as the UTC day it ran, as tauri-action's `pub_date` and electron-builder's
   `releaseDate` take the run's clock, and `min_reader = "0.0.1"`, the first version a reader with keys
   can be; without a key file or a secret it fails, as Tauri's bundler fails when a public key is set and
   the private key is missing; `docs/release.md`.)
   (2026-12-11: replaced by [ADR-0029](0029-garim-updates-itself.md), section 4: the tag's run no
   longer signs. `.github/workflows/sign-update.yml`, started by hand (`workflow_dispatch`) on the
   tag's ref, signs, and its job `sign` is the only one naming the environment `release`.)
2. Maintainer: the environment `release` set to "Selected branches and tags" with ONE rule, a TAG
   rule `v*`, and no branch rule (a branch named `v…` must not reach the key), with
   administrator bypass disallowed; a tag ruleset on `v*` with "Restrict creations", bypass for the
   maintainer only; both recorded in `docs/release.md`.
3. Maintainer, once (an agent enters no secret key or password into GitHub):
```
minisign -G -E -W -p garim-update-1.pub -s garim-update-1.key
tail -n 1 garim-update-1.key | gh secret set GARIM_UPDATE_KEY --env release && rm garim-update-1.key
minisign -G -E -p garim-update-2.pub -s /Volumes/<removable>/garim-update-2.key   # password; offline
```
The maintainer runs `minisign-2.0.0-macos.zip` (SHA-256
`011dbff0f96b630907b0e2b21f82219eeeff535c0798073384f61e1541922c86`), unzipped at user level by them, with
no system-wide install. The secret key is then on no developer machine; the second pair is the rotation key, offline behind a
password; both public keys are compiled in, either accepted; a lost or leaked one is replaced next release.
(As done on 2026-12-09: on the maintainer's word the coordinator made the environment, the tag rulesets
and key 1, whose secret went into the environment's secret unseen; key 2 was made by the maintainer and
is kept on their Mac behind its password, at their wish, not on an offline volume; `docs/release.md`.)

What GitHub's settings do (docs.github.com, read 2026-12-08). Environments: "Only branches and tags
that match your specified name patterns can deploy to the environment", and "Secrets stored in an
environment are only available to workflow jobs that reference the environment"; not stopped: "By
default, administrators can bypass the protection rules" (hence disallowed above), and a matching tag
runs the workflow file of its own commit. Rulesets, "Restrict creations": "only users with bypass
permissions can create branches or tags whose name matches the pattern"; not stopped: whoever holds a
bypass user's credentials. In practice that is the maintainer's `gh` token on the development Mac,
which agents use: an agent can cause a signed manifest by pushing a `v*` tag. That is the accepted
consequence of automatic signing, bounded by the next paragraph.

*What this buys, and what not.* Whoever controls the repository, its Actions or that token can sign, so
the signature does not protect against a takeover; it protects against a file substituted on the way.
Said plainly: with a manual check, a constant page and TLS to `github.com`, the signature prevents
almost no harm, since the one remaining case, a TLS-intercepting proxy, also controls the page the
browser opens; invariant 3 is met in form more than in substance. The signature is kept because the
invariant requires it and because a later installing updater would need it as its foundation. A forged
"newer version exists" reaches only a user who has just pressed 지금 확인 and offers the constant page,
which a repository attacker controls anyway; the key adds no push channel into installed copies.

*Precedents.* Tauri's updater guide (`tauri-apps/tauri-docs` at `d4eb31f`,
`src/content/docs/plugin/updater.mdx` L104-113): "While building your update artifacts, you need to have
the private key you generated above in your environment variables", with `TAURI_SIGNING_PRIVATE_KEY`
and, "optionally", `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`; it does not say where CI keeps them (its L228
also serves the manifest from `releases/latest/download/`). GoReleaser (`goreleaser/goreleaser` at
`091df2d`, `www/content/customization/ci/actions.md` L101-106) imports a GPG key and passphrase from
`secrets.GPG_PRIVATE_KEY` and `secrets.PASSPHRASE` in Actions, through a third-party action; it signs
release artifacts, not an update manifest, and Garim uses no third-party action in `sign`. Against:
Sparkle (`sparkle-project.github.io` at `597facd`, `documentation/index.md` L111): "we recommend keeping
the keys inside your Mac's keychain"; Mullvad signs on Qubes machines. Those two install on the
signature's strength, so their key runs code on every copy; here it does not (rule: see below).

**Dependencies**, in `garim-app` only, used by `updater` only:

| Crate | Version, licence, features | Why |
| --- | --- | --- |
| `minisign-verify` | 0.3.0, MIT | Verification only, no dependencies, by minisign's author; Tauri uses it |
| `ureq` | exactly 3.6.0 (`=3.6.0`: the agent is built through its `unversioned` module, which may change in any release), MIT OR Apache-2.0; `default-features = false`, `["rustls-no-provider", "platform-verifier"]` | One blocking GET; 33 crates on macOS against 133 for blocking `reqwest` |
| `rustls` | 0.23, Apache-2.0 OR ISC OR MIT; `default-features = false`, `["ring", "std"]` | `ureq` needs the provider passed in (with none it panics, `src/tls/rustls.rs`) |

They bring `ring` 0.17.14 (Apache-2.0 AND ISC) and `rustls-platform-verifier` 0.7.1 (MIT OR
Apache-2.0); `ureq`'s defaults (`aws-lc-rs`; `webpki-roots`, CDLA-Permissive-2.0, not allowed) are off.
`deny.toml` is unchanged: this set passed `cargo deny check licenses bans` with it in a scratch probe on
2026-12-08 (`webpki-root-certs`, CDLA, enters only on `wasm32`). rustls 0.23.48 deprecates
`crypto::ring::default_provider`: the one call carries `#[expect(deprecated, reason = ...)]`.
**One module**: a source-text test fails when a workspace `Cargo.toml` other than `garim-app`'s names
these crates, or a `garim-app` file outside `src/updater` names `ureq` or `rustls`; `clippy.toml`'s
entries for `ureq`'s request functions are a second signal only (`Agent::from(Config)` escapes them).
**On Windows** the host then imports three of Windows' own libraries it did not before: `ws2_32.dll`
(sockets, through the standard library's TCP), `bcrypt.dll` (`ring`) and `crypt32.dll` (the platform
verifier's certificate store); the packaging script's list of what the host may import names them for the
host alone, not for ONNX Runtime or the filters (`platform/windows/scripts/package.ps1`). They appear in
the first build whose host calls the updater (the About row); that the host can link sockets is kept to
the updater by the source-text tests above and below, not by the import list.
**Fuzzing**: a target `update_manifest` in the fuzz workspace (ADR-0014) feeds arbitrary bytes to steps
1 to 6 and must never panic (to the whole reader, and to the parser alone, since a fuzzer cannot
forge the signature that stands before it); seeds: a fixture signed with a test key by a pinned minisign version
(recorded in `tests/fixtures/SOURCES.md`) and its truncations. How it reaches the reader is the design's.

### Consequences

- Good: nothing fetched is run, nothing sent without a press, no timer, no version or id in the request.
- Bad: fixes are learnt only by pressing and installed by hand; GitHub (and on Windows and macOS a
  certificate authority) learns the IP; the signature does not survive a repository takeover; a replay hides an update.
- Not built: automatic checks, download, install, delta updates, channels, telemetry, in-app notes.
- License consequence: the three crates and the two they bring join `THIRD_PARTY_LICENSES.html`.

### Confirmation

Tests: `may_check` false but for a press; through a recording connector in place of the socket (no
listener, no name resolved), exactly the listed headers, no redirect off the list or to `http`; the pinned fixture verifies; refused: over 4 KiB, unsigned, legacy,
unknown key, bad `format`, `min_reader` above the running version, a redirect to
`evilgithubusercontent.com`, `githubusercontent.com.evil.example`, `github.com@evil.example` or
`http://`, a leading zero, a 30-digit field, an equal or lower version; `0.10.0` beats `0.9.0`, `0.2.0`
a running `0.2.0-dev`. The fuzz target runs in CI. On `release: published` (releases are made as
drafts), CI fetches the latest `garim-update.txt` and verifies it with the compiled-in keys, so a
release without it cannot become "latest" unnoticed. ADR-0010's smoke session: no IP without a press.

## Pros and Cons of the Options

- **(a) No check**: nothing to sign. Bad: users never hear of a fix; ADR-0003 already promises it.
- **(c) Download and install** (OBS, Signal, Bitwarden, Sparkle, Tauri): Sparkle has no system-extension
  handling, forums report failed replacements; an app-fetched installer skips SmartScreen (not verified).
- **(d) REST API** (KeePassXC): nothing signed, against invariant 3. **(e) `reqwest` / `native-tls`**:
  133 crates; `native-tls` banned; aws-lc 3.25 MB against 1.73 MB.
- **(f) The tag's page**: an address built from network input, against `rust.md`, for no gain.
- **(h) Offline key, the maintainer signs** (Mullvad, Sparkle): survives a takeover, but is a manual step
  each release, which the maintainer declined; required once the updater installs or checks by itself.
- **(i) Unencrypted key on the Mac**: refuted by the red team (the Mac holds the repository token too);
  and a copied key signs silently after the token is revoked, while (g) leaves a tag and a run.
- **(j) Automatic weekly check** (KeePassXC, Sparkle, WinSparkle): deferred to a later ADR. Jitter had
  no precedent; KeePassXC counts only successes and re-checks hourly; the tray process runs for weeks,
  so "after start" is no schedule; the clock cases (set back, sleep, time zone) were not designed.

## More Information

- **Rule sentences to amend** (each needs the maintainer's word, which the coordinator asks; all wording
  to be reviewed by the maintainer): `privacy-invariants.md`'s "gated behind a user-visible opt-in"
  becomes *"gated behind a user-visible opt-in: one press of the button that checks once. The updater
  never downloads or installs anything and never checks without a press; a change to either needs its
  own ADR, under which the updater first stops trusting the CI-held key (a new key, held offline by the
  maintainer, compiled in; the CI key removed from the accepted list)."* Its
  review item 2 gains *"The updater's TLS verifier reading the system's certificate store (on Linux,
  `rustls-native-certs`) is allowed."*; its "disallows the std net types elsewhere" gains "and the HTTP
  client's entry points". `CLAUDE.md` invariant 3's "updater crate" should read "updater module".
- `rust.md`'s fifth exception (`rust.md`, the paragraph on handing an address to Windows' own handler): the maintainer approved two more constants on
  2026-12-08 ("2. 응"); the coordinator amends it on that word to *"(the camera-privacy settings page,
  the System Settings pane of the camera extension's switch, the homepage, `mailto:` the e-mail
  address, the GitHub releases page `https://github.com/ndotcom/garim/releases/latest`)"*.
- Amended by the coordinator in the same pull request: `docs/ui-spec.md` 7 (the row 새 버전 자동 확인
  goes) and 7.1 (the button, its sentence, the results), and ADR-0003's Confirmation (CI signs with an
  environment secret; the updater checks and tells). Amends ADR-0007 (the rows above; the address
  list). Relates to ADR-0010 (its one IP user) and ADR-0014. Research note:
  `~/.garim-notes/updater-precedents-2026-12-08.md`. On it, not re-checked: the precedents (Mullvad's
  size bound included), the redirect chain, "latest" excluding pre-releases, crate counts and sizes,
  `ureq`'s panic with no provider, `minisign-verify`'s API, Apple's guidance. Unverified anywhere: the
  Mark of the Web; aws-lc on Windows; what GitHub logs.
