---
status: "accepted"
date: 2026-12-11
decision-makers: [maintainer, coordinator]
consulted: [research_notes/automatic-update-precedents.md, ADR-0012, ADR-0026]
informed: [contributors]
---

# Garim updates itself: on macOS it checks, downloads and installs by itself, on by default

> **Accepted by the coordinator under the delegation of 2026-12-02
> (self-approved), on the maintainer's answers of 2026-12-11**, quoted
> with their questions under "The maintainer's word". The maintainer has
> not read this text as a whole. Decisions marked **the coordinator's
> own** were not put to the maintainer as questions; they are to be
> reviewed by the maintainer with this ADR.

This ADR supersedes ADR-0026 in scope and relates to ADR-0003, ADR-0010
and ADR-0012. It decides WHAT must hold; the exact PROTOCOL of the swap
and of the restarts (R1 to R7 below) is the design's, written against the
code of ADR-0012's restart and checked with it: a protocol written here
without that code would break against it. The precedents, each pinned to
a commit, a tag or a dated URL with file and line, are in
`research_notes/automatic-update-precedents.md`; the sections of that
note are cited below as "note, B1" and so on.

## Context and Problem Statement

Until now Garim connects only when the user presses "Check now": one GET
of a signed manifest, which can only say "a newer version exists"; the
user downloads and replaces the app by hand (ADR-0026). Installed by
hand, the download is quarantined and macOS assesses it (Developer ID,
notarisation). The maintainer decided on 2026-12-11 that the first public
release, 0.1.0, updates itself. This ADR decides what Garim trusts before
it installs, where the update file comes from, when Garim checks and
installs, what must hold through the swap and the restarts, and the
sentences of the rules that change with it.

## Decision Drivers

- The maintainer's words of 2026-12-11 (below): 0.1.0, check, download
  and install by itself, on by default; and "릴리즈는 나만 할 수 있게".
- Invariant 3 as it stands ("off until the user enables it"), and the
  sentence of `privacy-invariants.md` that required dropping the CI-held
  key first; both change with the implementing pull request (section 11).
- Invariant 1 and the purpose paragraph of `privacy-invariants.md`: an
  update that interrupts a call's picture is a visible failure; a swap
  that fails must leave a working Garim or none, never a broken one.
- ADR-0012: the camera extension is replaced only by the new host's
  activation request, and a host that replaced it is blind once and
  restarts itself.

## Considered Options

1. Check and tell only (A).
2. Check, download and install by itself (B), asked at first run.
3. B, on by default (chosen).
4. B with the public build trusting key 2 only.
5. B with no signature check of the new app.
6. B, installing on quit.
7. B with a helper process for the swap.
8. B with the disk image as the update file.
9. B with a Rust archive library.
10. Sparkle itself.

## Decision Outcome

Chosen option: "B, on by default" (3), on macOS, because the maintainer
chose it (items 2 and 7), with two checks before anything is installed
(section 3) so that the manifest's key alone installs nothing.

### The maintainer's word

2026-12-11, verbatim, each with what was asked.

1. Unprompted: "다음버전부터 자동업데이트도 넣어줘".
2. Asked which version (가: 0.1.0; 나: the one after, recommended), how
   far (A: Garim checks by itself and tells, the user presses to install,
   recommended; B: it also downloads and installs by itself, only while
   the camera is not in use) and the default (on from the start, which
   changes invariant 3's "off until the user enables it"; or asked once
   at first run, recommended): "1. 가 / 2. B 자동업데이트 기본 활성화 /
   그리고 릴리즈는 나만 할 수 있게 권한을 제한해야 할 것 같아. 아무나 하면
   자동업데이트에 악성코드 유입 문제있음".
3. Told that one account can write to the repository and that tag and
   branch rules exist, and (wrongly; corrected in item 4) that only a
   manifest signed with the key they alone hold is accepted; offered a
   list of things to tighten further for automatic install (the public
   build trusting key 2 only; the signature covering the download;
   drafts never acceptable; when to install; optional settings on
   GitHub): "그럼 더 조이지마 그대로 가자".
4. Told the correction: the shipped build trusts BOTH update keys; key
   1's secret is the CI `release` environment's and signs on a pushed
   version tag; an agent with their log-in can push such a tag; the
   app's own signing and notarising are run by agents on the development
   Mac; so an agent, or whoever takes that log-in or that Mac, can
   produce an update Garim accepts, and with automatic install that
   reaches every user. Asked 가 (the public build trusts key 2 only; they
   sign each release's manifest by hand, the manifest carrying the
   download's hash; recommended) or 나 (as it is;
   "only I can release" then does not hold technically): "나. 지금
   그대로".
5. Told that `privacy-invariants.md` already says an updater that checks
   or installs by itself must first stop trusting the CI-held key, and
   asked whether that sentence is removed: "응".
6. Told that a file Garim downloads itself is not quarantined, so macOS
   does not assess it, and that with the arrangement of item 4 the
   GitHub log-in alone, without the Mac's certificate, could then put
   any app on every user's Mac. Asked 가 (before installing, Garim checks
   that the new app is signed by the same developer team as the running
   Garim, as Sparkle does; no extra step for the maintainer;
   recommended) or 나 (no check): "응 확인" (가).
7. Told that installing by itself needs things Garim does not have (a
   start with no window, a roll-back that also puts the camera extension
   back, a wake signal and a daily clock, a call app opening the camera
   during the swap), that it is the largest and most dangerous part of
   0.1.0, and that A would need a fraction of it; and once more that
   with "on by default" every user's Garim connects, checks and installs
   by itself with no notice and no question. Asked B as decided, or A:
   "자동업데이트의 범위: B".
8. Asked whether an update must also be notarised (the stapled ticket,
   checked without network; every release already is): "N: 확인" (yes).
9. Asked for two direct dependency lines, `security-framework` and
   `core-foundation`, both already in the shipped macOS app's dependency
   graph: "D: 추가".
10. Asked how the update is rehearsed, three ways with their costs
    (below, "How the rehearsal is done"): "자동업데이트 리허설: 1".

Everything below that is not one of these ten is **the coordinator's
own** decision, to be reviewed by the maintainer with this ADR; each
such section says so.

### 1. Scope (the coordinator's own)

macOS, in 0.1.0. Windows and Linux keep the manual check; [Changed
2026-12-21 for Windows: see the amendment of that day below; Linux keeps
the manual check. (Entered by the coordinator; wording to be reviewed by
the maintainer.)] every rule sentence below says "on macOS".

### 2. Trust (the maintainer's, items 3 to 5)

The two compiled-in minisign keys, either accepted; CI signs with key 1.
The rule sentence that required dropping the CI-held key first is
removed. Said plainly, once: whoever can make CI sign can produce a
manifest every Garim accepts. That alone no longer installs anything,
because of section 3's second check.

### 3. Two checks before anything is installed

**(a) The signed hash (the coordinator's own).** "The signature
covering the download" was on the list the maintainer answered with
"그럼 더 조이지마" (item 3), and the hash in the manifest was also part
of option 가 of item 4, which they declined. It is taken all the same,
and said here as such: without a hash in the signed manifest there is
nothing that tells Garim WHICH bytes to install, so automatic install
(items 2 and 7) cannot be built without it; it adds no step for the
maintainer. The manifest gains, for macOS, the update file's name, its
size in bytes and its SHA-256. Garim downloads
`https://github.com/ndotcom/garim/releases/download/v<the signed version>/<the signed name>`
(the name must match `[A-Za-z0-9._-]+`; redirects under the existing
host rule), refuses more bytes than the signed size, and goes on only if
the hash is the signed one. The file is unpacked only after that.
(Mullvad, TUF and Omaha sign metadata that carries hashes; Signal, Tauri
and Firefox sign the payload and bind the version to it: note, B1.)
`format` stays 1; a manifest without the macOS keys means "tell only",
as today.

**(b) The same developer** (that there is such a check: the
maintainer's, item 6; its exact form: the coordinator's own). The
unpacked app's code signature must be valid, with its nested code and
every architecture, strictly, and without the check going online
(`NO_NETWORK_ACCESS`: a validation must not open a connection from
outside the updater module), and must satisfy a requirement that names
Garim's bundle identifier, Apple's Developer ID anchor, the developer
team and, by item 8, notarisation. Squirrel.Mac checks an update against
the installed app's designated requirement with the first three of those
flags (nested code, strict, all architectures; Garim adds
`NO_NETWORK_ACCESS`)
([`Squirrel/SQRLCodeSignature.m`](https://github.com/Squirrel/Squirrel.Mac/blob/4ad097499fab/Squirrel/SQRLCodeSignature.m)
:50, 80, 127); Sparkle checks the designated requirement too
([`Autoupdate/SUCodeSigningVerifier.m`](https://github.com/sparkle-project/Sparkle/blob/ab7d71291238/Autoupdate/SUCodeSigningVerifier.m)
:48, 77) but avoids deep verification and accepts its archive signature
as an alternative
([`Sparkle/SUUpdateValidator.m`](https://github.com/sparkle-project/Sparkle/blob/ab7d71291238/Sparkle/SUUpdateValidator.m)
:371): Garim follows Squirrel in strictness and requires BOTH (a) and
(b). Tauri checks only the archive's signature and Stats only validity
(note, D2).

What (b) proves: the Developer ID certificate and, with `notarized`,
Apple's notarisation (the stapled ticket, read without network). So an
update needs what a hand install needs today. Measured on the
development Mac (Apple M1), 2026-12-11: `codesign
--test-requirement='=notarized'` passes on the installed, notarised
Garim and its extension and fails on an Apple-signed program that is not
notarised. NOT yet measured, and rehearsal rows before 0.1.0: that it
holds offline from the stapled ticket under `NO_NETWORK_ACCESS`, and
that a signed but not yet notarised Garim fails it. If it cannot be
satisfied offline, this comes back to the maintainer: the check does not
go online from outside the updater module.

The requirement, written out (the design may not shorten it: `anchor
apple generic` alone would also accept development signatures):

```text
identifier "<Garim's bundle identifier>" and anchor apple generic
and certificate 1[field.1.2.840.113635.100.6.2.6]
and certificate leaf[field.1.2.840.113635.100.6.1.13]
and certificate leaf[subject.OU] = "<team>" and notarized
```

Where the team identifier comes from: NOT from the source and not from
the build's environment (a value given at build time has no cited
precedent, and a build made without it would fail silently for every
user). The RELEASE script (`platform/macos/scripts/release.sh`, which
builds, signs and notarises a release; not `sign.sh --host`, which also
signs measuring bundles) writes the team into the host's `Info.plist`
before the signing (the signing script already writes the team into the
extension's property list; the value is then sealed by the signature and
is in every signed bundle anyway), and the running Garim reads it from
its own bundle. Sparkle and Squirrel.Mac take the requirement from the
installed app at run time (`SecCodeCopyDesignatedRequirement`; note,
D2); Garim reads the same fact from the same sealed bundle because the
safe binding has no call for the designated requirement. A bundle
without the entry (every unsigned or development build): no automatic
check, no download, no install; nothing connects by itself (the
measuring and development builds stay at no network). The bundle check
for a release refuses a release bundle without the entry, and the
release script runs `codesign --verify --deep --strict
--test-requirement` with the requirement above (the team taken from the
same keychain identity it signs with) on the app inside the mounted
image, and fails the release if it does not pass: a release whose entry
is missing or wrong, which would switch automatic update off silently
for every user, cannot be made. (Release builds accept no `--self-check`
argument today, `crates/garim-app/src/start.rs:10-11`; none is added.)

At start the running Garim checks itself against the requirement once
(`SecCode::for_self`); if that fails, automatic update is off for that
run: no check by itself, no download, no install. (A measuring bundle
signed without the entry, or signed and not notarised, is therefore
silent.)

How it is called: `security-framework` 3.7 is in the shipped macOS app's
dependency graph today (through the TLS verifier) and has
`SecStaticCode::from_path`, `check_validity(flags, &SecRequirement)`,
`SecRequirement::from_str`, `SecCode::for_self` and the four flags, all
safe; `from_path` takes a `core_foundation` URL. Two direct dependency
lines are added, `security-framework` and `core-foundation`, both
already compiled into the app (allowed by the maintainer, item 9). No
`unsafe`, no spawned `codesign`.

ORDER, and one honest limit: the zip is unpacked AFTER check (a) and
BEFORE check (b) (a bundle must exist to be checked). So `ditto` reads
bytes that only key 1 vouches for; what an attacker who can make CI sign
could do with a crafted zip at that step (an entry escaping the unpack
directory) is tested
(`a_zip_with_an_escaping_symlink_writes_nothing_outside`), and section
2's sentence is: a manifest alone installs nothing; it can make Garim
unpack a file. Sparkle checks its archive with the developer's key
before unpacking; Squirrel does not (note, D2).

### 4. Who signs the manifest, and when (the coordinator's own; a changed route, with its limits said)

The update file exists only after the app is signed and notarised on the
development Mac, after the tag's CI run. So the tag's run no longer
signs a manifest. This departs from "as it is" (items 3 and 4, where CI
signs at the tag) in WHEN and by WHICH workflow key 1 signs, not in who
can make it sign; it is the coordinator's own, forced by the hash, and
was told to the maintainer on 2026-12-11 with the summary of this
decision. A second workflow, started by hand on the TAG's ref
(`workflow_dispatch`, environment `release`), signs it when: the version
is the tag's (never an input); the release for that tag is a draft; it
has no `garim-update.txt`; the named asset is on it; the asset's SHA-256
equals the one given as input (printed by the Mac's release script).

What these conditions are and are not: they stop mistakes (the wrong
file, a second manifest by accident). They do not stop whoever holds the
log-in: that party can delete the manifest from the draft release, swap
the zip and dispatch again, or turn a published release back into a
draft; key 1 signs as often as it is asked while a release is a draft.
What limits that party is section 3 (b), nothing in this section. The
release checklist has three values compared before publishing: the hash
the Mac's script printed, the hash in the signed manifest, and the hash
of the zip on the draft release. Since agents prepare releases, that
comparison too reaches the maintainer through the party it would guard
against: it catches mistakes, not that party. Dispatching the signing
workflow for a real release, like pushing its tag and publishing it, is
done only on the maintainer's word for that release (conduct, not
mechanism).

### 5. The update file (the coordinator's own)

A zip of the stapled `Garim.app`, made with `ditto -c -k --keepParent`
(the form Apple's notarisation page uses for an app; the stapled ticket
is inside the bundle and survives) and unpacked with `/usr/bin/ditto -x
-k`, as Sparkle and Squirrel.Mac unpack zips (note, D1). Tauri unpacks a
tar in-process with Rust crates: not followed, it would add archive
dependencies. The disk image stays for first installs.

### 6. When Garim checks, and what it sends (the coordinator's own)

The first check is 30 seconds after start (Firefox's delay; one
precedent: Sparkle checks at once when overdue, Chromium within a
second); the later ones once a day (Sparkle's default), each at a random
moment within its day (not the first), in wall-clock time with a rule
for a clock set back (the design's) (Signal polls at a random time
within its interval; Chromium stretches one period in ten). After sleep
the timer fires once, not once per missed period (Sparkle). (Note, D9.)
The request is today's: one GET, `User-Agent: Garim`, no version, no
identifier. The download reveals to GitHub that this address runs a
version below the newest. "Check now" stays.

Metered and Low Data Mode networks: not detected. Apple's guidance is to
put off discretionary transfers on a constrained or expensive path
(`NWPath.isConstrained`, `isExpensive`); no updater surveyed does so on
macOS (Chromium's source says macOS has no mechanism it uses), and
`ureq` cannot see those flags (note, D7). Garim follows the updaters,
against Apple's guidance: a stated limit; the file is about 30 MB and is
fetched once per attempt: a file that was fetched and refused by a check
is not fetched again in the same run, and an update whose new Garim did
not come up is fetched again when it is tried again (R4: a small number
of times per run); the file is deleted after each attempt, and nothing
about it is kept across starts.

### 7. When Garim installs (the coordinator's own)

Only when all hold: Garim runs from `/Applications/Garim.app`;
`/Applications` and the bundle are writable by the user; the count of
apps reading Garim Camera is KNOWN and zero, no capture loop exists and
the window is not shown, for five minutes without a break, counted after
the last wake (`Instant` does not advance in sleep on macOS, so the
design needs a wake signal or wall-clock time, as Sparkle stores a
date); automatic install is not off for this run (section 3 b).

The five minutes have one precedent for an idle time before an
unattended install: Firefox on macOS restarts itself for an update after
300 s with no window (note, D6). Sparkle has a five-minute idle rule
too, but it decides when a scheduled update's ALERT may show at once,
not when to install, and it is not applied to background apps; Sparkle's
automatic installs wait for the app to quit (note, D6). Among the
menu-bar apps of note D6 only Stats installs by itself, at once, with no
idle condition; Rectangle, MonitorControl and Maccy install nothing by
themselves, and none of the four has an idle threshold before installing
or relaunching (searched, with the terms in note D6: none found).

The quit rule (`quit_allowed` then; `quit_cuts_a_reader`, inverted, since
pull request #912 of 2026-12-22) alone is not enough: it lets an unknown reader count
through; with the camera extension switched off the count stays unknown
and Garim never installs (About says a newer version exists). If
`/Applications` is not writable Garim asks for no password and About
says the same (Sparkle too declines to prompt during automatic installs;
Squirrel, Tauri and Stats prompt: note, D5).

An update whose camera extension would need the user's approval is not
installed unattended: Garim installs by itself only when a switched-on
extension of its own exists (then macOS replaces it without a prompt,
ADR-0012); otherwise About says a newer version exists and waits for a
press.

A pressed install (section 10) has its own conditions: the window is
shown by definition, so not "window hidden for five minutes"; still the
reader count known and zero and no loop.

Before the swap, on the unpacked bundle: section 3 (b); its version
EQUALS the manifest's; its minimum system version is at or below the
running system's; it holds the running architecture.

> **Changed on 2026-12-12** ("Amendment, 2026-12-12", below): R3, R4,
> R6 and R7 are replaced, R2 gains a sentence and R5 a clause. There is
> no roll-back after the hand-over. Read them there.

**The swap and the restarts: what must hold** (the protocol is the
design's; note, D3):

- **R1.** The bundle is replaced by the running Garim itself, with no
  helper process and no password prompt (Tauri renames its own running
  bundle; Sparkle and Squirrel use helpers because they do not relaunch
  themselves).
- **R2.** Before the bundle changes, the old process is sealed as
  ADR-0012's restart seals it (no loop may start, nothing more is loaded
  from the bundle), and the reader count is read AGAIN from its source
  after the seal; if it is not a known zero, the install is abandoned
  (the host is a background app and may be napped: a count from minutes
  ago is not enough).
- **R3.** The replacement: the new bundle is unpacked on the same volume
  in the system's item-replacement directory for
  `/Applications/Garim.app` (as Sparkle:
  [`Sparkle/SUFileManager.m`](https://github.com/sparkle-project/Sparkle/blob/ab7d71291238/Sparkle/SUFileManager.m)
  :668; one of the places outside the config directory, all listed in
  section 11); the installed bundle is renamed aside
  into that directory and the new one renamed into place; if the second
  rename fails the first is undone; if the undo fails too, no
  `/Applications/Garim.app` exists (R4's end (ii), and worse: nothing to
  start): a stated limit, with the power cut. Sparkle's fallback,
  Firefox, Squirrel and Tauri all do this and restore on failure. The
  atomic exchange (`renamex_np`, which Sparkle and Tauri try first) is
  NOT taken: its safe binding (`rustix`) is not in the shipped macOS
  app's dependency graph, so it would be a new dependency; the cost is a
  stated limit: a power cut between the two renames leaves no
  `/Applications/Garim.app`, and the user installs again from the disk
  image.
- **R4. The end of a failed update.** Whatever fails, at the end exactly
  one of these holds: (i) exactly one Garim of the OLD version runs from
  the OLD bundle, started fresh (never the old process unsealed in place
  when the successor had replaced the extension: a process that saw the
  old camera device never sees the replaced one; measured on the
  development Mac, four of four), and it has put the extension back (the
  replacement rule is "versions differ"; that macOS replaces the
  extension with a LOWER version without asking the user is NOT
  measured: a rehearsal row); or (ii) no Garim runs and no tray glyph is
  left. NEVER: the new program running over the old bundle's files, or
  two Garims. The roll-back is itself a launch chain with its own
  failure; the design writes it out against ADR-0012's code (one retake
  of the lock; taken: put the bundles back, then the fresh old start;
  held: quit) and proves the end state by a test per failure it can
  name. A version that failed is not banned for good (a first launch of
  a new notarised bundle may be slower than ADR-0012's measured ones):
  it is tried again at the next period, a small number of times per run;
  no time and no version is written to the settings file, and no state
  file is added (how many times per run: the design's). Known members of
  (ii) or worse, stated as limits: a successor that took the lock,
  replaced the extension and then died; the user's own Quit of the old
  Garim, or its crash, in the seconds the successor is still trying the
  lock.
- **R5. The chain ends, and nothing sits unseen.** [Changed 2026-12-16:
  see the amendment 'an update that leaves the extension alone': the
  chain below runs only when the update start replaced the extension,
  and its last frame is another.] An update start is
  blind to Garim Camera once (measured on the development Mac: six of
  six) and restarts itself once with NO WINDOW. A start with no window
  does not exist in Garim today (every start opens its window, and a
  shown main view asks for the camera): it is new start-up and window
  code, in scope, carried by the marker. The marker is ONE environment
  variable with more values, the existing restart marker; never a second
  variable (a launched Garim inherits the launcher's environment with
  only that one replaced). This AMENDS ADR-0012, whose rule restarts a
  blind Garim only when its window shows (Firefox's restart with no
  window is the precedent for restarting unseen). The process after the
  update start's restart is a plain restarted one: it never restarts
  again. If that one is blind too, it shows its window with the existing
  "reopen" frame. A ROLL-BACK START (the fresh old Garim of R4) replaces
  the extension too and so is blind once too: it carries its own value
  of the same marker and follows the same rule: one restart with no
  window, then a plain restarted one, the same end. NOT measured yet,
  and the first rehearsal rows: a start with no window that replaces the
  extension (every measured start had a window). An update start holds
  the starts of readers until its first verdict, so a call app that
  opens Garim Camera in those seconds waits instead of reading a dead
  camera; stated as a limit. Tests:
  `an_update_start_that_is_blind_restarts_once_with_no_window`,
  `an_update_start_restarted_once_never_restarts_again`,
  `a_blind_restarted_one_after_an_update_shows_its_window`,
  `a_rollback_start_that_is_blind_restarts_once_with_no_window`.
- **R6.** The old process hands over and waits by ADR-0012's own lock
  protocol and bounds; the design sets the wait for an update start so
  that a healthy but slow successor is never rolled back (ADR-0012
  measured the new Garim holding the lock 0.16 to 0.27 s after it was
  asked for; the rows measured on the development Mac on 2026-12-11
  gave 0.16 to 0.53 s; when the system's answer
  to the launch arrives relative to that was not measured, and the
  restart tries the lock once at that answer: that single try is not
  enough for an update, whose first launch of a new bundle may be
  slower), retakes the lock BEFORE touching
  the bundle again, and an update start refuses to run when the bundle
  it runs from is not of its own version.
- **R7.** The old bundle is deleted by the Garim that took over; if a
  user's own start took the lock instead, it may stay in the replacement
  directory, which the system clears.

App Management (macOS 13 and later): "Apps validly signed by the same
developer account or team will continue to be able to update each other"
([WWDC22 session 10096](https://developer.apple.com/videos/play/wwdc2022/10096/),
read 2026-12-11); check (b) has proved the team; Garim adds no
`NSUpdateSecurityPolicy` (Sparkle advises against it: note, D4). The
rehearsal confirms no prompt on a real machine.

**A revisit trigger.** ADR-0012's rule 2 (Garim started by a camera's
use and quitting 30 s after the last reader) is decided but not built on
macOS. When it is, five idle minutes never happen in a Garim that lives
only during calls, and a check 30 s after such a start would tell GitHub
when calls begin: this section and section 6 are decided again then
(install at quit becomes the natural moment, as Sparkle does).

### 8. Failures (the coordinator's own)

Logged by kind, without paths that hold a user's name; tried again at
the next period; no dialog, nothing in the tray (Sparkle's automatic
mode and Squirrel stay silent; Firefox tells after 10 failed checks;
Signal after one day: note, D8). About shows this run's last check, its
result and the version found, so a user who looks can see a Garim that
cannot update itself (this reverses `docs/ui-spec.md` 7.1, where a
result is shown only within a visit: intended). A file that fails its
hash or check (b) is deleted and not fetched again in that run.

### 9. Downgrade and freshness (the coordinator's own)

Only a version above the running one; no stored counter, no expiry
(Sparkle, Signal, Tauri: newer only; TUF and Mullvad add expiry and
counters, which need re-signing on a schedule: note, B1). A replay needs
GitHub itself to serve the old file.

### 10. The user's switch (the default: the maintainer's, item 2; the rest the coordinator's own)

One setting in Settings, 자동 업데이트, ON by default. Off: nothing
connects without a press. A press of "Check now" checks and, when a
newer version is found, offers to install it under the same conditions
and checks (Sparkle's manual check installs); it never installs without
that second press when the switch is off. After a pressed install the
successor shows its window (the user asked for it and expects one): a
pressed install's start carries its own value of the marker, and R5's
"no window" is for unattended starts only. No question at first run; no
rule of the repository requires a notice before the first connection
once invariant 3 is changed (ADR-0026's consent section was about the
press).

### 11. Where the code lives, the files it writes, and the rules that change

The check and the download stay in `garim-app`'s updater module (the one
place `clippy.toml` allows network calls; the download is a second GET
with a larger bound and its own deadline). The macOS-only parts (the
signature check, the replacement, the bundle's facts) live in
`garim-app`'s `platform` module, where the rules already allow
`cfg(target_os)`.

Files outside the configuration directory, all of them, for the rule's
review item 2: (1) the downloaded zip, in the user's cache directory for
Garim's bundle identifier (`~/Library/Caches/<bundle
identifier>/update/`), deleted after the install, after a refusal, and
at each start; (2) the unpacked new bundle and, after the replacement,
the old bundle, in the system's item-replacement directory for
`/Applications/Garim.app` (R3), deleted by the Garim that took over
(R7); (3) `/Applications/Garim.app` itself, replaced. Nothing else, and
no state file.

Sentences that change in the pull request that makes them true
(proposed wording; the exact words are the design's): `CLAUDE.md`
invariant 3 ("No network except the update check and, on macOS, the
download of an update: on macOS Garim checks by itself about once a day
unless the user turns that off, on Windows and Linux only on a press; an
update is installed only when its hash is the signed one and its code
signature is Garim's developer's and notarised."); `privacy-invariants.md`
(the opt-in sentence; the CI-key sentence removed, item 5; review item 2
as listed above); ADR-0003, ADR-0010 (its table of what may leave the
config directory), ADR-0012 (R5's amendment), ADR-0026;
`docs/ui-spec.md` 7.1; `docs/release.md`; README; the About and Settings
strings; the manifest's fuzz target and seeds.

### How the rehearsal is done (the maintainer's, item 10)

Garim reads only `releases/latest`, which serves published releases
that are not pre-releases. An update of one build to the next can
therefore be watched end to end only against published releases. Three
ways, each with its cost:

- **R-1.** Two published 0.0.x releases before 0.1.0 (say 0.0.4 with the
  updater, then 0.0.5). Cost: both are public downloads of rehearsal
  builds, each published on the maintainer's word; from then on every
  installed 0.0.x updates itself up the chain, which is also what proves
  the path that 0.1.0's users will take. Recommended.
- **R-2.** A rehearsal build that reads another address. Cost: a build
  switch in the updater, whose address is a constant today and whose key
  list is the same in every build (`crates/garim-app/src/updater/`); it
  would need an amendment of ADR-0026, and what is rehearsed is then not
  the shipped code path.
- **R-3.** No rehearsal of the whole path: tests with a fake release
  host and a stand-in directory only. Cost: the first real automatic
  update is 0.1.0 to 0.1.1, in the field.

Asked with these three and their costs, the maintainer answered on
2026-12-11: "자동업데이트 리허설: 1": R-1. Each of the two publications
still needs their word for that release.

### Numbers, and their conditions

Measured on the development Mac (Apple M1), 2026-12-11; none on another
machine.

- A start by Launch Services that replaces the extension is blind six of
  six; it says so 5.2 to 5.5 s after "completed"; the successor lists
  the camera at its first look; the lock is taken 0.16 to 0.53 s after
  it is asked for; the chain old, update start (blind), restarted
  successor takes about 8 s (ADR-0012: 7.4 to 8.5 s from the old
  Garim's start to the new one holding the lock).
- A reader across the replacement: grey within 0.19 s; disconnected
  14 ms after "completed"; no frame for 72 s in that session; a new
  session got the picture at once.
- The installed extension survives the bundle being moved out and
  another copied in (dozens of times).
- A process that saw the old camera device never lists the replaced one:
  four of four.
- Each replacement leaves one extension copy "terminated, waiting to
  uninstall on reboot" until the Mac restarts: about 170 on the
  development Mac.
- `codesign --verify --deep --strict --test-requirement='=notarized'`
  passes on the installed 0.0.3 and its extension and fails on an
  Apple-signed program that is not notarised.

### Stated limits

- A call app that starts reading Garim Camera in the seconds of the swap
  and the two restarts finds the camera grey, then gone until it is
  chosen again (ADR-0012's limit; the restart alone was measured at 7.4
  to 8.5 s).
- Another user's session on the same Mac is not seen (Sparkle documents
  the same limit: note, D10).
- If the developer team ever changes, no installed Garim can update
  itself across that change (both checks are required; Sparkle's
  rotate-one-of-two route is not available): the user installs by hand
  once.
- Metered and Low Data Mode networks are not detected (section 6).
- A failed undo of the first rename, or a power cut between the two
  renames, leaves no `/Applications/Garim.app` (R3).
- The members of R4's end (ii) or worse named in R4.
- A call app that opens Garim Camera while an update start holds the
  starts of readers waits (R5).
- `ditto` unpacks bytes that only key 1 vouches for (section 3, ORDER).

### Consequences

- Every installed Garim on macOS connects to GitHub about daily; its
  presence on a network is observable by timing.
- A release needs: the tag's run, the Mac's signing and notarising, the
  upload of the image and the zip, the hand-started signing workflow
  with the zip's hash, then the publish.
- Each update that replaces the camera extension leaves one old
  extension copy "terminated, waiting to uninstall on reboot" until the
  Mac restarts (measured on the development Mac: about 170, no harm
  seen).
- To put code on users' Macs through the update, one needs the ability
  to make CI sign (the GitHub log-in), the Developer ID certificate (the
  development Mac's keychain) AND Apple's notarisation of that build.
  Agents on that Mac can use both today (item 4); the maintainer
  accepted the arrangement.
- An update waits for five idle minutes; it can still collide with a
  call that starts in the seconds of the swap (section 7).
- The swap is the largest new failure surface in 0.1.0.
- License consequence: no code is copied from the precedents; two direct
  dependency lines (`security-framework`, `core-foundation`) of crates
  already in the shipped macOS app's dependency graph.

### Open for the design

The manifest's keys; the scheduler in wall-clock time against a clock
set back, and "since the last wake" (the window already measures the gap
between wall and monotonic time); the protocol of R1 to R7 against
ADR-0012's code, written and checked against that code; the start with
no window; the marker's values; what About shows in each state, and the
strings; a pressed install's flow; the tests below.

### Confirmation

Tests:

- a fake release host; a replacement in a stand-in directory;
- a wrongly signed, an un-notarised, an other-version and a
  newer-minimum-system bundle, each refused;
- a zip with an escaping entry:
  `a_zip_with_an_escaping_symlink_writes_nothing_outside`;
- each failure of R4 ending in its stated state;
- `an_update_start_that_is_blind_restarts_once_with_no_window`,
  `an_update_start_restarted_once_never_restarts_again`,
  `a_blind_restarted_one_after_an_update_shows_its_window`,
  `a_rollback_start_that_is_blind_restarts_once_with_no_window`;
- the release script's `codesign --verify --deep --strict
  --test-requirement` on the app inside the mounted image, failing the
  release when it does not pass, and the bundle check refusing a release
  bundle without the team entry.

Rehearsal rows owed (not measured on 2026-12-11), run by R-1:

- a start with no window replacing the extension;
- App Management when Garim replaces its own bundle;
- the extension put back to a lower version without a prompt;
- `notarized` satisfied offline from the stapled ticket;
- a signed, not notarised Garim refused;
- the first launch time of a new notarised bundle.

### Corrections, 2026-12-11

What the lanes' designs and measurements changed or made exact after
this record was accepted. (Entered by the coordinator; wording to be
reviewed by the maintainer.)

1. **Section 3 (b), where the release check takes the team from.** It
   said the release script runs the requirement check with "the team
   taken from the same keychain identity it signs with". The check is
   stricter: the script reads the team back from the host's `Info.plist`
   in the bundle it has signed, builds the requirement from THAT value,
   and fails the release unless the value also equals the signing
   identity's team. So the check proves the entry the running Garim will
   read, not only the signature.
2. **Section 3 (b), the entry's name.** The entry is the top-level
   string `GarimDeveloperTeam` in the host's `Info.plist`: ten characters
   of A to Z and 0 to 9. Electron stores its team the same way, as a
   top-level key written by its signing tool and read by the app
   (`ElectronTeamID`: electron/electron 23bdf02a8c8c,
   `shell/app/electron_main_delegate_mac.mm`; electron/osx-sign
   575d27645fa1, `src/util-entitlements.ts`); Sparkle's keys are
   top-level with the prefix `SU`.
3. **Section 3 (b), what the requirement is tested on.** Measured on the
   installed, notarised 0.0.3 (`codesign --verify --deep --strict
   --test-requirement`, the full requirement): it passes with and without
   `--deep`, fails with another identifier and fails with another team;
   and with `--deep` the requirement is tested on the app itself only,
   the nested code's signatures being verified: the camera extension
   alone does not satisfy the app's requirement (it has its own
   identifier, as it must), and the app passes all the same. Whether the
   Security framework's call behaves the same under the flags of 3 (b)
   is still to be confirmed with a probe at the release script's hand
   run.
4. **Section 5, quarantine.** `ditto -c -k` stores extended attributes,
   quarantine among them, and `ditto -x -k` restores them; `--noqtn` does
   not keep the attribute off, at packing or at unpacking (measured on
   macOS 26: the attribute travels in the archive's AppleDouble entry).
   So the release script refuses to make the update file when any file
   of the stapled app carries `com.apple.quarantine`; what the running
   Garim does with an unpacked bundle that carries it (remove it or
   refuse the update) is left to the protocol's design.
5. **Section 3 (b), the Security framework's call: confirmed** (the
   macOS lane's hand run of the release script's new pieces, on a bundle
   signed and notarised for the purpose; nothing installed).
   `SecStaticCodeCheckValidity` with all architectures, nested code and
   strict validation, and the FULL requirement of 3 (b), returns success
   with `kSecCSNoNetworkAccess` and without it, and "requirement not
   satisfied" (-67050) with another team under the flag. The limit
   stays: that Mac was online and had seen the ticket; "offline, on a Mac
   that has never seen the bundle" is still a rehearsal row.
6. **Section 5, what the update file holds, measured.** The zip of that
   bundle (26,188,951 bytes) holds nothing outside `Garim.app/`; unpacked
   with `ditto -x -k` it gives `Garim.app` alone, with no quarantine. The
   embedded provisioning profiles are written into the bundle as new
   files with the profile's bytes only: files downloaded with a browser
   carry `com.apple.quarantine` and the where-froms attribute, a plain
   `cp` keeps both, `cp -X` still keeps quarantine, and writing over an
   existing file keeps its attributes (all measured). The bundle check
   refuses any file of a bundle that carries either attribute. Every
   signed bundle made before this carried them on the two profiles; none
   was published (the draft release of the third rehearsal was removed on
   the maintainer's word, "초안 릴리즈 지워도 됨", 2026-12-11; its tag
   stays).
7. **Rows still owed, added.** Gatekeeper's assessment of a quarantined
   copy of the notarised bundle (`spctl --assess --type execute`, no
   launch) is "accepted, Notarized Developer ID", as for the unquarantined
   one. Whether a dialog shows at the FIRST START of a quarantined,
   notarised Garim was not measured (a system dialog nobody in that
   session may answer) and is a rehearsal row. The host must not rely on
   a bundle it downloaded being free of quarantine; remove or refuse is
   the protocol's design. The release script's own signed path, end to
   end, is first proved at a rehearsal tag.

### Amendment, 2026-12-12: no roll-back after the hand-over; where the update is unpacked

**Self-approved by the coordinator under the delegation of 2026-12-02;
reported to the maintainer the same day, who may reverse it. Wording to
be reviewed by them.** It changes decisions of section 7 that were the
coordinator's own, not the maintainer's ten items.

Why. The macOS lane planned the path from a checked update file to a
running new version (four drafts, three red-team readings, 2026-12-12).
The roll-back that R4 to R7 described was the source of the plan's
worst failures: an old process that retakes the lock in the gap of the
new version's restart moves the new bundle out and finds the old one
already deleted, so no Garim is left; and a rolled-back start tries
again in its next run, without end. Read at source, no updater whose
tree was searched puts the old version back once the new one is in
place: Sparkle logs "Error: Failed to relaunch bundle at %@"
(`Sparkle/InstallerProgress/InstallerProgressAppController.m:409`) and
its `Documentation/Installation.md:117` says "The target application is
not ever relaunched on failure."; Squirrel.Mac logs "Could not launch
application at %@: %@" and exits with success
(`Squirrel/ShipIt-main.m:303`, `:308`); Tauri logs "failed to restart
app" (`crates/tauri/src/process.rs:152`, in tauri-apps/tauri); the one Firefox file read
(`toolkit/mozapps/update/updater/launchchild_osx.mm:183`) logs "Failed
to run application" and does no more. Every restore they have is for a
failed swap, which is kept here and tightened. (Each file at the commit
of its project in the table of sources below.)

What is lost, stated: after a hand-over that fails, no Garim runs until
the user starts it, and it is then the new version; a release that
cannot start stays broken until it is installed again by hand. Against
the second stands a new step of the release ("The start before the
signature", `docs/release.md`): the notarised bundle from the very zip
that is about to be signed is started once and seen to process a frame.

- **R2, added.** Before the first rename a reader's demand or the
  user's opening of the window ends the install and is served; the
  count of readers is read again immediately before the first rename,
  from its source or from a copy that carries its time (which of the
  two is the design's), and anything that is not a known zero, an
  unknown count too, ends the install; after the first rename nothing
  ends it. A person
  outranks an unattended install. Precedent: Firefox cancels its
  unattended restart when a window opens
  (`toolkit/mozapps/update/UpdateService.sys.mjs:7640-7643`: "Window
  opened. Cancelling"); Sparkle's silent updates are "installed after
  the app terminates" (`documentation/gentle-reminders/index.md:22`, in
  Sparkle's documentation repository, not its source tree, at the commit
  of the table below);
  Squirrel aborts when the app runs again
  (`Squirrel/SQRLInstaller.m:369`). Sparkle and Squirrel wait for a
  quit, which a tray app that lives for weeks cannot follow; Garim
  follows Firefox's form.
- **R3, replaced.** The update is unpacked, and the installed bundle
  parked, in ONE fixed directory of Garim's own,
  `~/Library/Caches/<bundle identifier>/update/` (`new/`, `old/`,
  `refused/`), used only when it lies on the volume of
  `/Applications/Garim.app`; on another volume Garim does not install
  by itself and About says a newer version exists. Before any use the
  directory and its parent must be real directories of the user (not
  links), the update directory private to the user. Nothing is unpacked
  until the old process is sealed and its wait has passed; the zip's
  hash is taken again immediately before the unpack. The installed
  bundle is renamed aside into `old/` and the new one renamed into
  place; the new bundle is then CHECKED AGAIN IN PLACE (section 3 (b)'s
  checks, and no regular file with more than one link); if the second
  rename fails the old bundle is renamed back, and if that check fails
  the new bundle is first moved out; either way the same process runs on
  unsealed, not trying again in that run; if that undo fails, no `/Applications/Garim.app`
  exists (a stated limit, with the power cut). Every failure before the
  first rename unseals at once and Garim runs on. After the check in
  place the new bundle's modification time is set to now, as Sparkle,
  Tauri and Firefox do (`Sparkle/SUFileManager.m:591-633`;
  `plugins/updater/src/updater.rs:1626-1628`; `updater.cpp:3531-3537`);
  a failure of that does not stop the hand-over. The running bundle's
  team entry, which the check in place compares with, is read once at
  start-up and held in memory: after the first rename its file lies in
  a directory the user can write. The atomic exchange is still not
  taken.
  Why a fixed directory and not the item-replacement directory: the
  next Garim must find the parked bundle again to delete it, and Apple
  says of that directory "you should not rely on the existence of that
  temporary directory after the app is exited" (`NSFileManager.h:210`,
  SDK 27.0).
- **R4, replaced. The end of a failed update.** Before the old process
  hands over, a failure ends with the OLD bundle in place and the same
  old process running on (it never touched the extension, and no other
  Garim ran: it holds the lock throughout); or, if the undo itself
  fails, with no `/Applications/Garim.app`: that process then releases
  the lock, removes its tray glyph, shows one window saying Garim must
  be installed again, and exits when it is closed. AFTER the hand-over
  there is NO ROLL-BACK: the checked new bundle stays in place whatever
  happens; if the new version does not come up, no Garim runs until the
  user starts it (the product has no login item, and a start caused by
  a camera's use ends at once), and it is then the new version. NEVER:
  the new program running over the old bundle's files, or two Garims.
  No time and no version is written to the settings file, and no state
  file is added.
- **R5, one clause changed.** An update start holds the starts of
  readers until the driver says the listed camera is the one that
  stays (`listed_stays`, ADR-0012), or decides its one restart, or its
  bound passes; not "until its first verdict". [Changed 2026-12-17:
  until then the clause read "until this process lists the camera
  again or decides its one restart"; a listing alone can be the old
  device still listed while the replacement has not happened. The
  hold itself is built with slice G9c1; until then this clause states
  what that slice will do.] The
  roll-back start, its marker value, and the test
  `a_rollback_start_that_is_blind_restarts_once_with_no_window`
  go with the roll-back.
- **R6, replaced. The hand-over.** When the check in place has passed,
  the old process releases the instance lock, launches
  `/Applications/Garim.app` by that path with the marker, and waits for
  the system's answer: on "launched" it exits; on a refusal or no
  answer within the bound it logs that and exits. It launches once and
  never tries the lock again. The bound is set from the rehearsal's
  measured first launch of a new notarised bundle.
- **R7, replaced.** The old bundle is deleted by the next Garim that
  holds the lock and runs from `/Applications/Garim.app`, at its start,
  from the fixed update directory by exact names; never by the process
  that parked it. The zip is deleted there too, and also by the process
  that refused it, as a refused bundle is after its undo. Nothing is
  left to the system.
- **Section 11, the files and tools.** Files outside the configuration
  directory, all of them: the update directory above (the downloaded
  zip, `new/`, `old/`, `refused/`), and `/Applications/Garim.app`
  itself, replaced. Nothing else, and no state file; the
  item-replacement directory leaves the list. Programs started, each by
  absolute path with a cleared environment: `/usr/bin/ditto` (the
  unpack) and `/usr/bin/xattr` (the quarantine attribute removed, then
  proved absent by its output and an empty error output); a `plutil`
  spawn only if the design finds no safe reader in a crate this ADR
  already names. No tool's output, no path under the home folder and no
  team identifier is logged.
- **Quarantine (correction 4 of 2026-12-11 left it to the design):
  removed, then proved absent, and the update refused only if it is
  still carried.** Sparkle, Squirrel.Mac and Firefox remove it; none
  refuses a quarantined download. Sparkle removes the attribute from
  the root and every item without following links and goes on after a
  failure (`Sparkle/SUFileManager.m:120-164`), its caller only logging one:
  "Not big enough of a deal to fail the entire installation"
  (`Autoupdate/SUPlainInstaller.m:48-53`). Squirrel.Mac removes it from every item
  before its second signature check, and an error other than "no such
  attribute" fails the install (`Squirrel/SQRLInstaller.m:655-695`,
  called at `:257`). Firefox runs `/usr/bin/xattr -dr
  com.apple.quarantine` on the installed bundle just before the
  relaunch and ignores the result
  (`toolkit/mozapps/update/updater/launchchild_osx.mm:76-81`, called at
  `:159`). They differ in when (before the swap, before the check,
  after the swap) and in whether a failed removal matters. Proving the
  attribute absent and refusing only an update that still carries it is
  stricter than all three and is Garim's own choice, with no precedent
  of its own. (Each file at its project's commit in the table of
  sources below.)

**Ten points of the app side, settled on 2026-12-12** (found by the UI
lane's fact check of its plan against this ADR; the coordinator's own):

- Section 7 lists "writable by the user" as a condition, and About tells
  the user when it does not hold. So writability is READ before a
  download and before an install, and a Mac that fails it is never
  sealed; the first rename's failure is still handled.
- Section 5's "deleted after each attempt" and section 11's "after the
  install, after a refusal, and at each start": an install postponed
  under R2 (a reader's demand, the user's Open, a condition that stopped
  holding) is not the end of an attempt: the verified zip stays for this
  run only. A refusal deletes it, and every start sweeps the directory.
- The update directory also holds the download while it is partial,
  `<name>.part`, renamed to the zip's name only after its size and hash
  are right; the sweep removes it by that exact name.
- With the switch off (section 10): the first press checks and offers;
  the second downloads, verifies and installs as a pressed install, with
  no third press when the conditions hold; nothing is fetched before the
  user asks. Sparkle with automatic downloads off and Firefox with
  `app.update.auto` false both fetch nothing before the user's action
  (`SPUUIBasedUpdateDriver.m:268-277`; `UpdateService.sys.mjs:4048-4056`).
- The update file's name (section 3 (a) says it "must match
  `[A-Za-z0-9._-]+`"): it must also END IN `.zip`, lower case: every
  character in `[A-Za-z0-9._-]` and the suffix, in the app's reader and
  in `scripts/update-manifest.sh` alike. The file is downloaded under
  its signed name into the update directory, beside that directory's own
  `new/`, `old/` and `refused/`; a signed name equal to one of them, or
  `.` or `..`, would break the unpack and the sweep, and with the suffix
  none can be signed. A bare `.zip` passes both, only so that the two say
  the same; the workflow names the file itself. Length: the reader refuses a name above 250 bytes,
  a bound derived and not chosen (the file system keeps a name of up to
  255 bytes, `NAME_MAX`, and the download writes `<name>.part`); the
  script refuses above 128, a margin of about four times a release's
  name (27 bytes today). The signer is the stricter of the two on
  purpose: everything it signs lies inside what the reader accepts. The
  character set and the suffix are the same in both and tested with the
  same names; the length is tested at 128 and 129 in the script's tests
  and at 250 and 251 in the reader's.
- The manifest's format, for whoever changes it later: new keys only,
  written in TOML 1.0; a key's type and meaning never change, and a
  change of shape goes through `format` and `min_reader`. An installed
  Garim ignores keys and tables it does not know; the reader of the
  macOS table (the UI lane's slice of the app side) must keep to that for keys inside its table and for other
  platforms' tables. Its OWN table: when it is ABSENT, Garim tells of
  the version only (section 3 (a)); when it is PRESENT AND MALFORMED the
  check fails as a whole (#693, 2026-12-12; the UI lane's decision in
  its plan, with what it read at source: Sparkle fails the whole appcast
  on an item that cannot be built, `SUAppcast.m:218-229`; Tauri fails
  the response on a platform entry lacking `url` or `signature`,
  `updater.rs:82-87, 626-638`; python-tuf rejects the whole targets
  metadata, `_payload.py:1573-1574`; against: Velopack reads it as "no
  update", electron-updater announces and then errors). That is why the
  format rule above matters: a key whose type changed would make every
  older macOS Garim show a failed check each day.
- The check at start (section 3 (b) says "checks itself against the
  requirement once (`SecCode::for_self`)"): that call alone cannot
  carry the strictness of the release script's check. Read by the UI
  lane on 2026-12-12 in Apple's open-source Security
  (`apple-oss-distributions/Security`, tag `Security-61901.120.67`,
  commit 97c3a4296c1ea06b0fe1877a7e616aa84450b5b2, under
  `OSX/libsecurity_codesigning/lib/`): `SecCodeCopySelf` accepts no flag
  (`SecCode.cpp:71-75`); the validity check of running code accepts the
  strict and no-network flags but neither "all architectures" nor
  "nested code" (`SecCode.cpp:254-268`), and a flag outside the accepted
  set is an error, not ignored (`cs.h:160-166`); those two are flags of
  the static check of a path (`SecStaticCode.h:143-153`:
  `kSecCSCheckAllArchitectures`, "By default, only the native
  architecture is validated."; `kSecCSCheckNestedCode`). The no-network
  flag on running code needs macOS 11.3 (`CSCommon.h:229-234`), below
  Garim's minimum system. So the start makes BOTH checks, each against the requirement:
  the dynamic one of the running code (strict, no network), which shows
  that this process is the signed one; and the static one of its own
  bundle (`SecCode::for_self` → its path → `SecStaticCode::from_path` →
  the check with all four flags), which is the check the install makes
  of the successor in place, so the two agree. Through the two crates
  item 9 names, by their safe API: no `unsafe`, no `codesign` spawn. The
  check runs on its own thread, off the start path; a failure, a panic
  inside it, or no verdict yet all read as "does not update itself".
  AS BUILT (#696, 2026-12-12): the running code's path is first turned
  into the bundle's path (the path itself if it ends in `.app`, else the
  walk up from the executable), since no source says which of the two
  the system returns for an app; "not a bundle" reads as off. The
  verdict is pending, passed (carrying the team for the install's later
  check; the team is never logged and its debug text is a fixed word) or
  off with a kind; only "passed" permits anything; one log line, a fixed
  word and a status code. Started from the window's start only; on
  Windows and Linux nothing runs and the verdict stays pending. MEASURED
  on the development Mac with a scratch probe on the installed 0.0.3
  (68 MB, online): the static check passes in 260 to 400 ms in twelve
  runs, a wrong team fails in about 90 ms, the four flags are accepted
  together; NOT measured: the running code's passing check, the first
  check after a restart of the Mac, and `notarized` with the network
  off, which stay rehearsal rows. The licence auditor's note: the
  `security-framework` crate says its DOCUMENTATION is adapted from
  Apple's under APSL-2.0 (doc comments only; nothing of it is compiled
  in); its declared licence, `MIT OR Apache-2.0`, is what `cargo deny`
  and the licence page read.
- The schedule (section 6), as #698 built it (2026-12-12; the UI lane's
  design, two red-team readings): the check 30 s after the scheduler is
  made is day 1's; from then one check in each 24-hour window, at a
  fraction of the window drawn once per window; a check that is due is
  held until it is taken; a take sets the next one in the window after
  the present. Nothing is stored, and a scheduler exists only while the
  setting is on. A WAKE from sleep is a pass in which the wall clock has
  run more than 1 s ahead of the monotonic clock (the amount Signal
  Desktop's detector of a suspended process flags; Tailscale uses 150 %
  of its tick; ordinary clock steps stay below it); a sleep that passes
  several due moments gives one check, for the window that holds the
  present. A STRETCHED pass, after which the idle time is counted anew,
  is a monotonic gap above 5 s: a margin, not a measured threshold,
  against a worst gap of 607 ms in 154,991 hidden passes over 21.6 hours
  on the development Mac (median 502 ms). That run's limits: the Mac
  was kept from sleeping, it was unattended, the host had a tray item,
  and the monotonic clock would not show a sleep; a Mac that may
  idle-sleep is a rehearsal row. The next due moment is computed with
  checked arithmetic and "never due" is a state of its own: with
  saturating arithmetic a check would have come due on every pass once
  the values reached the type's limit.
- The automatic check as built (the UI lane's slice F2, 2026-12-13):
  one in-memory schedule lives for the run on macOS; it is asked only
  while the setting is on, the system is macOS and the check at start
  has passed. Time spent with the setting off counts: an overdue check
  runs soon after it is turned on, and the toggle never adds a check
  inside an interval (Sparkle `SPUUpdater.m` l.505-512, 555-586,
  985-1032; WinSparkle `updatechecker.cpp` l.307-331; Firefox's timer
  manager: as the UI lane read them). A check that finishes while the
  day's check is due takes it; a press earlier in the day does not move
  the schedule (Firefox's timer ignores a check from About), so a day
  can have one small request more: a stated limit. Nothing is stored,
  so every start asks once, 30 seconds in. A failed scheduled check
  waits for the next day. The rule sentences (invariant 3;
  `privacy-invariants.md`) say the check only; the maintainer accepted
  them on 2026-12-13 ("오케이"); the download and the install are added
  to them, and shown again, with the install.
- A compiled-in ceiling of 256 MiB on the signed size of the update
  file; above it Garim tells only. No full precedent: TUF clients
  compile in maxima for metadata only and bound a target by its signed
  length (python-tuf `tuf/ngclient/config.py:54-57`), electron-updater
  caps a download at the declared size, Velopack and WinSparkle have no
  cap. The cap guards the disk against a manifest signed by a
  compromised CI (section 2's actor); it is raised one release before a
  file would outgrow it.

**Citations of this ADR that said more than their sources** (found by
the macOS lane; each with the line that corrects it):

1. R3's "as Sparkle `SUFileManager.m:668`" for the place of the unpack:
   Sparkle unpacks in its cache directory (`Autoupdate/AppInstaller.m:617`:
   "NSString *extractionDirectory = [SPULocalCacheDirectory
   createUniqueDirectoryInDirectory:cacheInstallationPath];") and uses
   the item-replacement directory only across volumes
   (`Autoupdate/SUPlainInstaller.m:181-182`).
2. R3's "Firefox … do this" for the two renames with a restore: Firefox
   renames `Contents` inside the bundle
   (`toolkit/mozapps/update/updater/updater.cpp:3207`, `:3223`); the two
   renames with a restore are Sparkle's fallback
   (`Autoupdate/SUPlainInstaller.m:254`, `:309`) and Tauri's.
3. R7's and section 11's "which the system clears": Apple's header says
   the opposite (quoted under R3 above), and Sparkle removes its own
   (`Autoupdate/SUPlainInstaller.m:405`).
4. Section 3's "Sparkle checks its archive with the developer's key
   before unpacking; Squirrel does not": Sparkle unpacks a normal app
   update before it validates it (`Autoupdate/AppInstaller.m:277-278`;
   `Documentation/Installation.md:52`: "We can't require validation
   before extracting for normal application updates because they allow
   changes to EdDSA keys."). Garim's order, the signed hash before the
   unpack, is stricter than both, not the same as Sparkle's.

Seven more sentences of this ADR say slightly more than their sources
(on Sparkle's either-or of its two signatures, Squirrel's restore,
Tauri's renames, Sparkle's helper, where Sparkle reads the requirement,
Sparkle's prompt, and one line number in Firefox's updater); they touch
no decision and are corrected when the design cites them.

**Stated limits, added.**

- After a hand-over that fails, no Garim runs until the user starts it.
- A crash or a power cut between the two renames, or inside an undo,
  leaves no `/Applications/Garim.app`; the old bundle is then in
  Garim's cache directory, and the user installs again.
- During an install Garim starts no loop for about 20 s plus three
  terms not yet measured (the unpack and first check; the swap and the
  check in place; the system's answer to launching a new bundle); from
  the first rename on, an app that opens Garim Camera gets the driver's
  own frame, and before it such an app ends the install instead.
- A program already running as the user can, by changing the unpacked
  update at the right moment and killing Garim during its last check,
  leave its own bundle at `/Applications/Garim.app`, which App
  Management would otherwise have refused it; what macOS then grants
  such a bundle was not measured (Apple's TN3127 speaks of the
  microphone and does not name the camera). A write through a file
  opened before the second rename, after the check in place, cannot be
  closed by an unprivileged Garim; Squirrel's second check has the same
  residue.

**Rehearsal rows.** Removed: the extension put back to a lower version.
Added: the two `xattr` commands on a quarantined unpack; App Management
on a rename of Garim's own bundle, and what shows when it is blocked;
after the swap every way of starting Garim starts the new version; the
swap under a running, sealed Garim, then the launch, then the old
bundle deleted while the old process exits; the first launch time of a
new notarised bundle renamed into place; App Nap under the install
conditions; the camera permission across the swap; a real call app
against the readers' hold; the sealed time's unknown terms. Described
and NOT planned for 0.1.0: what macOS grants a bundle of another
signer left at Garim's path (it needs such a bundle planted on the
development Mac).

### Amendment, 2026-12-14: what "it holds the running architecture" means, and how the unpacked bundle is read

Entered by the coordinator from the UI lane's closed design of the
checks on an unpacked bundle (slice G3, #733) and the macOS lane's
change of the release checker (#730); wording to be reviewed by the
maintainer.

- **The architecture.** Section 7's "it holds the running architecture"
  means: the bundle's main executable is a THIN Mach-O file for the
  architecture this process was built for. A universal file is refused,
  also one that holds exactly one slice: for a universal file the
  kernel picks the best-graded slice of the family, not a named one, so
  "holds a slice for this architecture" would not say which code runs.
  The check reads the file's first bytes itself (the 64-bit
  little-endian magic, the processor type, the file type "executable")
  and also requires what the kernel requires of a main executable:
  dynamic linking and position independence. It runs no `lipo`: on a
  Mac without the developer tools that name is a stub that raises the
  system's install dialog.
- **The release side holds the same rule.** `check-bundle.sh`'s rule
  `arch` refuses every Mach-O file that is not thin (#730), so that a
  release the installed Garim would refuse does not pass the checker.
- **The property list.** The keys the checks need from the bundle's
  property list (its version and minimum system version among them)
  are read by `/usr/bin/plutil` in the form the release scripts
  already use (`-extract <key> xml1 -o -`, a five-line answer whose
  shape is checked), because none of the crates this ADR names reads a
  property list safely and a new dependency is not taken for a few keys.
  A tool is run on a bundle whose signature and notarisation were
  already checked (section 3 (b)), with a fixed path and fixed
  arguments.
- **One entry.** `platform::check_update_bundle_at(app, &UpdateExpected)`
  is what the later slices call; nothing calls it yet.
- **Where the bundle is unpacked.** The directory is `new/` under the
  update's work directory (the amendment of 2026-12-12 says where that
  is).

New rehearsal rows: `plutil -extract … xml1` gives the same five-line
answer on macOS 14 (not verified there); no tool the
install path runs raises the developer-tools dialog on a Mac without
them; `ditto` refuses or strips an archive entry whose path climbs out
with `..`. The two macOS 14 rows need a machine that runs it; whether
one exists is asked of the maintainer.

### Amendment, 2026-12-14 (second): after a put-back; two stated limits; one rehearsal row

Entered by the coordinator as this ADR's owner, on questions from the
UI lane's design of the swap (slice G4); the coordinator's own, wording
to be reviewed by the maintainer.

- **"Not trying again in that run" (R3) means nothing more is installed
  in that run.** After a put-back (the second rename failed and the old
  bundle was renamed back, or the check in place refused the new bundle
  and it was moved out) the process installs nothing more until it is
  started again: no later release found in the same run and no pressed
  install; About says that the next start tries again. Why: a process
  that has just seen its own swap fail, or a bundle change between two
  checks, stops installing; and it is the smaller mechanism (what could
  not be tidied in the update directory needs no report, since the next
  start's sweep clears `new/`, `old/` and `refused/`).
  This DEPARTS from the four updaters read, none of which records "do
  not try again" (read at source by the UI lane; where a copy's commit
  could not be confirmed it is said): Sparkle drops the resumable
  update and schedules its next check as usual
  (`Sparkle/SPUCoreBasedUpdateDriver.m` l.243-247, l.353, l.388 and
  `SPUInstallerDriver.m:148` at ab7d71291238; `SPUUpdater.m:872,
  888-889`, commit of the copy not confirmed; `Autoupdate/AppInstaller.m`
  not read); Squirrel.Mac goes back to idle and its check loop goes on
  (`Squirrel/SQRLUpdater.m` l.396-399, l.409-413, l.454-456, l.534-539
  at 4ad097499fab; its replacement runs after the app has quit, so it
  cannot fail in the same run); Tauri's plugin keeps no failure state
  and leaves a retry to the host app (`plugins/updater/src/updater.rs`
  l.921-925, l.933-941, commit of the copy not confirmed); Chromium's
  `keystone_install.sh` has failure exit codes and one unused code "try
  installation again later" (l.31-54, revision of the copy unknown).
  Garim follows none of them here, for the reason above.
- **A stated limit: a stop between the refusal in place and the
  moving out.** If the process is killed or the power fails after the
  check in place has refused the new bundle and before that bundle is
  moved out, the refused bundle stays at `/Applications/Garim.app` and
  the old one in `old/`. If the refused bundle can start (a refusal for
  a file with more than one link, or for a version that is not the
  release's, leaves a validly signed Garim), it runs, and its sweep at
  start-up deletes the parked old bundle. It needs a bundle that passed
  every check before the swap and is refused in place, and a stop
  within that moment; where a program did the changing it is the limit
  about a program running as the user, stated above. No marker is added
  for it.
- **A stated limit: refused in place and not movable.** If the bundle
  is refused in place and cannot be moved out (the update directory
  became unwritable between two steps, or `refused/` could not be made),
  the outcome is R4's "no app in place" with the refused bundle still
  at the path and the good one in `old/`: the old process shows its
  window and exits. If the user then starts what is at the path and it
  starts, its sweep deletes the parked old bundle. No mechanism is added.
- **A rehearsal row:** the check in place, run by the old process on
  its own former path after the swap, passes a good bundle and refuses
  a changed one. None of the four updaters checks after its swap, and
  nothing read says whether the system's signature check answers from
  the files now at the path or from the running program. What is at
  stake: the process holds only the team; an answer from the old
  running bundle (the same team, valid) would be a FALSE PASS of the
  signature step. Until the row is measured, the swap's design says
  that it assumes the files at the path are read, and its tests cannot
  prove that part.

### Amendment, 2026-12-14 (third): the install's sequence

Entered by the coordinator as this ADR's owner, on questions from the UI
lane's design of the sequence (slice G6); the coordinator's own, wording
to be reviewed by the maintainer. Sources were read raw by the UI lane at
the revisions given (its record: the lane's precedents note of
2026-12-14; where a file was not read it says so).

- **The point of no return** is the hand-over of the swap job to its
  worker, moments before the first rename; R2's "before the first
  rename" is read so, because the machine that takes inputs cannot see
  the rename itself. A reader of Garim Camera, or any other demand, that
  arrives between the hand-over and the rename is not served until the
  swap's outcome (that reader gets the driver's own frame for the
  moment, as it does from the first rename on). Only Sparkle names such
  a point, and puts it earlier, before any file is moved
  (`Autoupdate/AppInstaller.m:527`, `_willCompleteInstallation = YES` at
  the start of `startInstallation`, tag 2.6.4; before it a dropped
  connection ends the install, after it the drop is ignored); Squirrel.Mac
  makes the whole install one transaction (`SQRLInstaller.m:401, 420`,
  commit 4ad0974) and Firefox keeps persisted states and retries from
  "pending" (`UpdateService.sys.mjs:133-143`): they disagree.
- **"Read again immediately before the first rename" (R2)** means: a
  known zero of the reader count that is at most 11 seconds old at the
  hand-over of the swap (the watch's published bound of 10 s plus the
  last look's slack of 1 s), whatever the spacing of the passes; the
  stamp is the keeper's clock taken before the turn asks the source. A
  reader that began inside that bound can be missed, and then meets the
  driver's own frame during the swap: the limit this ADR already states
  from the first rename on, moved earlier by the bound.
- **A quit after the point of no return.** The swap is finished first.
  After a put-back or "nothing moved" the quit is then carried out; after
  a good swap the lock is released and the process exits WITHOUT
  launching the new Garim (the user asked it to stop; the new bundle
  starts at the next start, which is a plain start: section 7's hold of
  readers and its windowless restart do not run for it). From the start
  of an install until its end the tray's Quit, and any quit Garim itself
  decides, is an input to the machine in an ordinary pass and does not
  close the window's viewport: a requirement on the slice that wires the
  sequence, with a test. The exit path waits for the swap's outcome and
  for nothing else, with no bound of its own; nothing is shown meanwhile.
- **A quit the toolkit cannot defer.** winit implements no
  `applicationShouldTerminate:` (0.30.13,
  `src/platform_impl/apple/appkit/app_state.rs:63-73, 166-171`), so a
  Cmd-Q, a system quit and a logout reach Garim only when its loop is
  already exiting. The exit path then still waits for the swap; a logout
  or shutdown that does not wait that long is the kill row. How long the
  system waits is not in Apple's documentation that was read (TN2083:
  loginwindow sends each GUI process a quit Apple event and halts the
  logout if one refuses; the AppKit pages for `applicationShouldTerminate:`,
  `terminate(_:)` and sudden termination: no number of seconds).
- **After a failure that is not a refusal** (the hash cannot be taken
  again; an unpack error; the swap's "nothing moved"; a job that could not
  be started) that version is not tried again in that run, as after a
  refusal; after a postponement it may be. This departs from the four
  updaters of the second amendment, none of which keeps such a state, for
  that amendment's reason; the next start tries again.
- **A swap that panicked** leaves the disk in a state the process cannot
  describe: it is read as "what is at the path is unknown", the lock is
  released and the last window is shown. That window must not state as
  fact that no Garim is installed: it says that the update was
  interrupted, that Garim may or may not be in place, and what to do if
  it does not start. It can so ask a user to install again while the old
  Garim is in place (a panic before the first rename); the alternative
  is a sealed Garim that never exits. R4 gains this case beside the
  failed undo.
- **The last window and a quit.** With no app in place the last window
  is shown whatever quit was asked through Garim (a tray Quit during the
  swap gives way to it). When the loop is already exiting (Cmd-Q, a
  system quit, a logout) no window can be drawn and the process ends
  without it, with nothing at `/Applications/Garim.app`: a stated limit
  beside the kill row.
- **A lock that cannot be released after a good swap.** Nothing is
  launched and the process exits, the new bundle in place; the user's
  next start is the new version. The lock's own contract asks this (a
  caller that gets an error must not start a successor) and the restart
  obeys it. It departs from the projects read, which cannot see a failed
  release and rely on the system dropping the lock at exit and on a
  successor that waits or takes over: Firefox's `releaseUpdateMutex`
  "returns nothing and checks nothing" and its profile lock's `Unlock`
  always returns success (`UpdateService.sys.mjs` l.573-580;
  `nsProfileLock.cpp:531-567`); Chromium only logs and Tauri's
  single-instance plugin discards the error (the UI lane's note, Q7; one
  Chromium file and one Firefox file were not found and not read);
  Sparkle and Squirrel have no such lock. A release that failed has shown
  the lock's file to be in a state the code does not understand; starting
  a process on the hope that an exit mends it is not taken. Cost: one
  start by the user on an event that should not occur.

New rehearsal rows: how long macOS waits for Garim at a logout and at a
shutdown before it kills it, and whether a process may block in its exit
handler on the main thread for the length of a swap.

### Amendment, 2026-12-14 (fourth): which start sweeps the update directory

Entered by the coordinator as this ADR's owner, on a question from the
UI lane's design of the sweep (slice G7); wording to be reviewed by the
maintainer.

R7 ("deleted by the next Garim that holds the lock and runs from
`/Applications/Garim.app`, at its start") and the sentence "every start
sweeps the directory" are narrowed: the sweep runs in a start that
opens the window, and in the start with no window when that one is
built; the start caused by a camera's use does NOT sweep. That start
takes the lock and drops it on the next line and exists to end at once:
a sweep on a thread would be cut off a moment later, and a sweep in line
would hold that start up with the lock held. Garim's own start already
keeps its check of itself out of that start for the same reason.
Outside Garim the precedent is partial and Firefox's alone: one function
(`nsAppRunner.cpp`, `ShouldNotProcessUpdates`) skips update processing
in a background-task start when another instance runs, and on
`--first-startup` leaves a stale update to the update service: kinds of
start that leave update work to a later ordinary run; it is about
applying an update, not about clean-up, and its first rule does not
cover a start that holds the lock. No second, independent precedent is
claimed; the other files read by the UI lane (Chromium's
`setup_main.cc`, Sparkle's `SPUBasicUpdateDriver.m` and `SUHost.m`,
Squirrel's `SQRLUpdater.m` and `SQRLInstaller.m`) show no clean-up kept
out of a kind of start, and no wider search was run. Cost: left-overs
wait for the next start that opens the window; the swap refuses to
install over them.

Required of later slices: the start with no window calls the same
entry; no download or install begins before a start's sweep has ended;
a download is stopped before a restart releases the lock. The sweep
never lists or touches the update directory's siblings (another
directory of Garim's, the CoreML cache of ADR-0028, lies beside it).

### Amendment, 2026-12-15: no pressed install without a switched-on camera extension; one line in About

Entered by the coordinator as this ADR's owner, on two questions from
the UI lane's design of what About shows of an install (slice G8);
self-approved under the maintainer's delegation of 2026-12-02 and
reported to them; wording to be reviewed by the maintainer.

1. **Section 7, the camera extension (the paragraph "An update whose
   camera extension would need the user's approval").** Its last clause
   said that without a switched-on extension About "waits for a press".
   It does not: a press installs under the same conditions as an
   unattended install in this respect. While no switched-on camera
   extension of Garim's own exists, About offers no install button; it
   says that a newer version exists and that it can be installed once
   Garim Camera is switched on (`about-install-camera-off`). Why: the
   reason of that paragraph holds for a press as well. An install that
   replaces the app while its extension is not switched on leaves the
   new extension waiting for the user's approval in System Settings, at
   a moment the user did not choose and from a start that shows only a
   window; the set-up screen already leads the user through that
   approval, and after it the update installs as any other. This makes
   the pressed install stricter, never looser. The switch off
   (section 10) changes nothing here: a press offers the install only
   when the extension is switched on.
2. **Section 8, what About shows.** "About shows this run's last check,
   its result and the version found" stays, and an install's states
   (offered, downloading, ready, installing, failed, not possible on
   this copy) are shown in the SAME one line under the version, not in
   a second one: the first state that applies is shown, an install's
   state before the check's result. One line has one announcement for
   assistive technology and cannot contradict itself (a second line
   could say "up to date" beside "installing"). The exact order and
   texts are `docs/ui-spec.md` 7.1's.

### Amendment, 2026-12-16: an update that leaves the extension alone; the blind chain's last frame

Entered by the coordinator as this ADR's owner; self-approved under the
maintainer's delegation of 2026-12-02 where it is the coordinator's own,
and on the maintainer's word where one is quoted; wording to be reviewed
by the maintainer.

1. **R5 and the extension's own version.** An update start replaces the
   camera extension only when the extension's version differs from the
   installed one's (ADR-0019's and ADR-0012's amendments of this day).
   Between releases it only rises; the updater installs only newer
   versions, so an older extension comes back only when a user puts an
   older Garim in by hand, and only if that Garim's extension version
   differs. When the version does not differ the start is EXPECTED not
   to be blind and not to restart: measured once, for a manual start of
   a newer host over a kept extension, on one Mac (2026-12-16: the
   camera found at the first look, no restart). That an automatic update
   start behaves the same, and that an open reader keeps its picture
   across such an update, are owed by rehearsal rows.
2. **An update that changes the extension is installed unattended like
   any other.** Asked whether such an update should install only on a
   press, the maintainer answered "자동업데이트가 낫지 않을까"
   (2026-12-16), read by the coordinator as: decision B stands whole.
3. **R5's last frame.** When an update start did replace the extension
   and the restarted Garim still does not list the camera, it shows its
   window as R5 says, and the frame it shows is the last set-up screen
   as ADR-0012's amendment of this day changes it (switch Garim Camera
   off and on; quit and open Garim; restart the Mac), not the earlier
   "open Garim again". This is one of two cases in which an unattended
   update ends with a window the user did not ask for (the other: R4's
   failed undo); without it a user would learn that the camera is gone
   inside a call. The fault behind it (macOS not starting a replaced
   camera extension) is a stated limit of the automatic update; a
   release that changes the extension says so in its notes, with the
   cures in their order and the last resort.

### Amendment, 2026-12-16 (second): the disk image and the update file are signed and notarised in the tag's run

Entered by the coordinator as this ADR's owner, on the maintainer's word
where one is quoted; wording to be reviewed by the maintainer.

Section 4 fixed who signs the MANIFEST. This fixes who signs the
application. Until now the signed, notarised image and the update file
were made on the maintainer's Mac and attached by hand, so a release
needed that Mac. Asked whether it must, the maintainer chose signing in
GitHub's CI with secrets and no approval per run (2026-12-15: "나로 해").

1. **How.** The release workflow builds an unsigned bundle in one job
   and signs it in another that builds nothing: the bundle's archive is
   handed over with its SHA-256, compared before any secret is in a
   step's environment and again by the release script before it looks
   for the identity. The signing job runs for a `v*` tag only, in a
   second environment, `developer-id` (tag rule `v*`, administrator
   bypass off, no required reviewer), with a read-only token, a
   temporary keychain and seven secrets (the Developer ID identity and
   its export password, the two provisioning profiles, an App Store
   Connect API key with its identifiers). A third job, which holds a
   write token and no environment, attaches the four files to the draft.
   No job holds both an environment and a write token; convention tests
   pin every step of the three jobs verbatim.
2. **What this changes, said plainly.** A GitHub log-in with admin
   rights on the repository is now enough to produce a signed, notarised
   Garim; before, the Mac's keychain was needed as well. What stands
   between: who may create `v*` tags (repository admins, by the tag
   ruleset) and the environment's tag rule. The sessions that work on
   this repository use the maintainer's `gh` log-in; they create a tag
   only on the maintainer's word, which is a rule, not a barrier.
3. **An exposure the maintainer accepted (2026-12-15: "괜찮아").** The
   archives travel between jobs as workflow artifacts kept for one day;
   the repository is public, so for that day anyone signed in to GitHub
   can download the signed, notarised image from the run's page, before
   the maintainer has looked at it and whether or not the draft is
   published. "A draft only the maintainer sees" no longer describes a
   tag's run exactly. Removing the artifacts in the attaching job would
   need a second write permission there, and signing and attaching in
   one job would put the environment and a write token together; both
   were rejected.
4. **Considered.** *Signing stays on the Mac:* a release needs that
   Mac. *A required reviewer on the environment:* the maintainer chose
   no approval per run. *An Apple ID with an app-specific password for
   the notary service:* an API key is narrower and can be revoked alone.
   *A self-hosted runner on the Mac:* not allowed here. Precedents, read
   at the projects' own workflow files: the keychain's mechanics are
   GitHub's own guide ("Installing an Apple certificate on macOS
   runners"); for the notary credential Ghostty uses an API key and OBS
   and WezTerm an Apple ID with an app-specific password (they disagree;
   Garim takes the key); OBS, Ghostty and WezTerm keep their secrets as
   plain repository secrets and none uses an environment, of which
   GitHub says that any user with write access can read them through a
   workflow: Garim departs from them with an environment limited to
   `v*` tags and a signing job that builds nothing.
5. **Not verified until the first tag's run that uses it** (the next
   rehearsal): that the seven values are right and the notary key's role
   is enough; whether the hosted image holds Apple's Developer ID
   intermediate certificate (the job fetches it from Apple and compares
   a pinned SHA-256 if not); whether an archive downloaded inside a job
   carries a quarantine attribute; what a hosted runner's environment
   sets that the release script refuses. The one-run form on the
   maintainer's Mac stays as the fallback.

### Amendment, 2026-12-17: what an unattended update start shows, the third word of the marker, and the readers' hold

Entered by the coordinator as this ADR's owner; self-approved under the
maintainer's delegation of 2026-12-02; wording to be reviewed by the
maintainer. Built by slice G9c1; nothing sets an update word before the
slice that installs, and until the start with no window exists (G9c2)
every product start opens its window shown, so the rule's new input is
exercised by tests only. The hold of item 4 is the one part that is live
for a forged word.

1. **A third word in the one variable.** The restart of an unattended
   update start that never showed its window hands on `back-silent`.
   That process is a successor (it never restarts) and has no window.
   A forged `back-silent` gives a Garim that never restarts and (from
   G9c2) sits in the tray, reachable by the tray, a second start or the
   system's reopen.
2. **When Garim has something to tell the user, the window is shown.**
   An unattended update start, and the process restarted after it, have
   no window until the restart rule ends in ask, give up, failed or
   still missing: then the window is shown on that screen. It is also
   shown when the camera's set-up needs the user: its screens for
   approval, a restart of the Mac, or a failure (the screens "refused
   by a policy", "Garim is not in Applications" and "the extension's
   state cannot be read" among them). A launch that failed
   shows it too. In every other case Garim stays in the tray. A window
   Garim shows by this rule does not take the focus. Stated limit: a
   set-up screen exists only while Garim Camera is not listed; while the
   old device is still listed and an approval waits, there is no screen,
   Garim shows nothing and runs on the old device, as ADR-0012's limit
   says for a start with a window; the window is shown when the old
   device goes and the step appears. The state "not requested" shows no
   window: an unattended install happens only where a switched-on
   extension exists (section 7), so it is not expected after one.
3. **Once this process's window has been shown** (by item 2, or because
   the user opened it: the tray, a second start, the system's reopen),
   the start is an ordinary one: all of ADR-0012's guards apply and its
   restart hands on `front` or `back`. For an unattended update start
   whose window has never been shown, the restart rule does not ask that
   the window be shown; every other condition of ADR-0012 stands (the
   frontmost guard and the unsaved-settings guard included). Precedent
   for keeping the frontmost guard: ADR-0012's own (a restart must not
   take the screen from what the user is doing).
4. **The readers' hold has three ends and its own clock.** An update
   start (pressed or unattended) holds only the START of readers, from
   its first pass, until the first of: the driver says the listed camera
   is the one that stays (`listed_stays`, ADR-0012); a restart attempt
   was made; its bound. It stops only readers' starts: a loop the
   window starts (the window shown) runs during the hold as always, so
   until the start with no window exists the hold bites only once the
   user hides the window. Once ended, the hold does not return in that
   process, though the driver's fact may turn false again. There is no
   hold where there is no camera extension. Everything else waits for
   the bound, the cases with no camera found included: with no Garim
   Camera device a reader has nothing to open, and a set-up that needs
   the user shows its window by item 2 whatever the hold does. Who
   reaches the bound: a driver whose facts never settle; an approval
   waiting behind the old device; a request that failed or was given up
   beside the old device; an "after a restart of the Mac" answer; a
   blind start whose restart rule asks without an attempt (the ordinary
   block then still holds readers; a give-up counts as a failed attempt
   and so ends the hold, as in an ordinary start); a run in which a
   lagging read made the driver's fact false for good (the safe
   direction). At the bound one log line with no field is written.
5. **The bound is built from parts,** not chosen: the launch step's
   limit (11 s on macOS), an allowance of 2 s from the driver's "may
   open" to the reader watch's first look in a start with no window,
   the value `garim-vcam` exports for "from the first look to the
   latest ordinary verdict" (35 s on macOS; ADR-0012), and a margin of a
   quarter of that sum (for a read asked from outside the driver's
   schedule that is still in flight, and for what the driver's test
   cannot prove about a late queue): 60 s on macOS. Tests tie the
   constant to its parts. An ordinary update start ends its hold long
   before: at about the second listed look after the read, or at the
   restart's decision. A forged update word therefore costs one start
   that holds readers for at most the bound and restarts at most once.
6. **Not measured.** How long the driver's fact takes to turn true on an
   ordinary start, and how long the old device stays listed after the
   read in a process that saw it, are by the code and not measured; they
   are rows of the first rehearsal that runs this hold on a release
   host. Whether one look after the read could suffice in place of two
   is held until then (ADR-0012's fact is built on two).
7. **The start with no window (added with slice G9c2).** From that
   slice a start whose marker says it follows an unattended update, or
   is that start's successor, opens no window on macOS, where the
   menu-bar item is there to reach Garim by: the window is made clear
   and hidden where it is created, with its animation off, and is shown
   only by item 2 or when the user opens it (item 3). Elsewhere, or
   with no tray, the window opens as in any start, with one log line
   (a silent word is produced on macOS only; a forged one elsewhere
   gives an ordinary window). So the preface's "every product start opens
   its window shown" holds only until that slice. Measured on the
   development Mac on 2026-12-17: twelve recorded starts with no pixel
   of Garim's on screen, the front never taken; they were starts of a
   scratch build held one or two seconds before its window was made,
   not installed and not following a real update; the screen capture
   was not shown to see a Garim window standing for less than about
   0.3 s, and the window list, which caught opaque windows of about
   70 ms, cannot see a clear one: so no instrument used can show that
   nothing of the clear window is on screen for an instant; and
   whether hiding alone, without making the window clear, would do was
   not measured. A person's look at the real screen is therefore a gate
   before the release that first carries an unattended update
   (`docs/release.md`).

### Amendment, 2026-12-17 (second): the pressed download

Entered by the coordinator for slice G9b2 (the UI lane's closed design);
the rule sentences that follow from it are entered in the same change
and shown to the maintainer before the integration branch merges to
main.

- **What is fetched, and when.** Until the unattended slice nothing is
  fetched by itself: a press of 지금 설치 is the only cause (a press on
  a file that is ready begins the install with the slice that installs;
  before it, it does nothing). One attempt
  per press; no retry by itself. The numbers: 20 minutes in all for one
  download; 60 seconds for one read that stalls (the client's per-read
  timeout: it does not cover the name lookup and the TCP connection,
  which only the 20 minutes bound).
- **When a download is stopped.** Before a restart releases the
  one-instance lock (the fourth amendment of 2026-12-14), and also at
  quit. After the stop it creates, renames and removes nothing more; its
  thread and connection can live until its next read returns or the
  process ends.
- **A refusal is by file.** A fetched file that is refused is refused
  as that file (version, name, size, SHA-256), and that file is not
  fetched again in the run; the same version signed again is another
  file and is offered afresh. Only a file whose length or SHA-256 is
  not the signed one is refused (and a caller's error). Every other
  failure (no connection, TLS, the deadline or the 60 second bound, a
  status, a redirect, a short body, the file system, a failed thread)
  bars nothing: the button may be pressed again, any number of times,
  and nothing is retried by itself.
- **While the camera extension's state is unknown** the Version screen
  shows nothing that offers or promises an install: no offer, no
  "ready", no camera-off line. This departs from the two-valued reading
  of the amendment of 2026-12-15, item 1, so that no line stands on a
  fact that was not read. The Version screen asks for a new read at
  once and then at most every 5 seconds, while the window is not hidden
  to the tray and the extension's answer decides what the screen shows
  (a file is ready, or no lasting reason stands, no download runs and
  nothing bars the offer for the run: a file refused in this run, a
  sweep at this start that did not end clean, a download that was
  stopped); otherwise nothing is asked.
  A window that is minimised, covered or on another Space counts as not
  hidden to the tray: a stated cost.

### Amendment, 2026-12-17 (third): the pressed install: readings and decisions

The coordinator's own readings of this ADR for slice G9d (the UI lane's
closed plan), dated here so that the sections they read stay as they
were written. Nothing installs by itself until the unattended slice: a
pressed install only.

- **The where-froms sentence** of correction 6 ("what the update file
  holds") speaks of the release side's checker
  (`platform/macos/scripts/check-bundle.sh`). The install's own check
  owes no refusal for where-froms.
- **The own-version refusal** of the first R6 went with R6's
  replacement: the check in place verifies the signature and the
  version, and the launch is by path after it.
- **How a failed install is told.** A refused bundle of any kind (its
  place, unreadable, signature, team, version, minimum system,
  architecture), and a zip that no longer has its signed hash when it
  is hashed again: "by hand" (the releases row), and that file is not
  fetched again in the run. Every other failure (a put-back, nothing
  moved, an unpack error, the worker, the discard): "again after a
  restart", with no releases row; for a pressed install the line
  `about-install-failed-again` (the `-automatic` line belongs to the
  unattended slice). A postponement: back to ready. After anything
  that spends the run (a put-back and four rarer cases) nothing more
  is installed or offered in that run, also when a later check finds a
  newer version. "About says that the next start tries again" (the
  second amendment of 2026-12-14) is read so until the unattended
  slice.
- **What ends a pressed install before its hand-over** (the
  coordinator's decision of 2026-12-17): every change of screen and
  every opening ends it and is served: Back and Escape from the Version
  screen, a bar button, the tray's Open, Settings and Help, every
  "opened again" notice. Hiding the window to the tray does not. A
  reader of Garim Camera is seen as the reader count, not as a start
  (reader starts are blocked while the install is sealed); a wake and
  a quit end it too. Back and Escape and the tray's Help go beyond the
  four acts R2 names; they are read as "the user's opening of the
  window" in its sense. While a press is pending or the install is
  sealed, the Version screen says that leaving it stops the
  installation. After the hand-over nothing ends it.
- **One press fetches and then installs, while the user is on the
  screen** (the coordinator's decision of 2026-12-17, on the UI lane's
  amendment of its plan). The ten points say that a press "downloads,
  verifies and installs as a pressed install, with no third press when
  the conditions hold". That is read so: a pressed download that ends
  "ready" goes on to install by itself only if, in the pass that reads
  its end, the window is visible, has the keyboard focus and shows the
  Version screen, and no wake (or jump of the clock) was seen since the
  press and no restart is launching; and this going-on is dropped if
  the window is hidden or loses the focus before the install begins;
  a report of visibility or focus that is not yet known counts as "no"
  in both. Otherwise, and when a condition of the install does not hold (a
  reader counted, the extension not known to be on), the file rests at
  ready with its button, and a press installs it. From the moment the
  install is sealed it is a pressed install like any other: leaving the
  Version screen or opening the window ends it; hiding the window or
  turning to another application does not. Precedents (read at source
  by the UI lane, 2026-12-17; they disagree, and none does this): the
  two that have a window ask again when a user-started download ends
  and wait for the press: Sparkle's status window ("Ready to Install",
  the button "Install and Relaunch"; `SPUStandardUserDriver.m`) and
  Firefox's About dialog ("Restart to update";
  `aboutDialog-appUpdater.js:285-302`). Squirrel.Mac and
  electron-updater have no window and install after the app has quit;
  Tauri's `download_and_install` runs to the end with no question. No
  project read uses the state of a window in place of a press: Garim
  does so only for the instant described, and otherwise does what
  Sparkle and Firefox do. Stated limits: the rule knows that the window
  is in use, not that a person is at the Mac; a locked session is not
  known on macOS; after the seal, turning to another application stops
  nothing and the new version's window comes up in front.
- **The launch wait's starting value** is the restart's own launch
  deadline, 5 seconds, until the rehearsal row that R6 names (the
  measured first launch of a new notarised bundle) decides it.

### Amendment, 2026-12-18: the pressed install as built (slice G9d, #837)

What the second and third amendments of 2026-12-17 decided is built on
the integration branch. Recorded here as built, with what the reviews
found:

- **One press.** A press of 지금 설치 fetches and then installs while,
  at the download's end, the window is visible, focused and on the
  Version screen and no wake came since the press; otherwise the file
  rests at Ready and a further press installs it. From the seal on, an
  install that followed a download is a pressed install like any other.
- **A fresh read.** The install begins only on a read of the extension's
  state submitted after the press and answered (`refresh()`'s ticket,
  #832; within 11 s, the driver's `FRESH_READ_WITHIN`). Three stricter
  readings stand: nothing begins while the latest read is `Failed`;
  "nothing read" beside an extension shown on begins nothing; a
  quitting window close while sealed is a quit first. It waits once for
  a set-up request to end and once for a loop to end, each bounded: at
  most 38 s of "installing" before it begins.
- **What it runs and writes.** Three spawned tools with an empty
  environment (`/usr/bin/ditto`, `/usr/bin/xattr`, `/usr/bin/plutil`);
  the signature check is made inside the process. `new/`, `old/` and
  `refused/` under the update directory, two renames; when the second
  rename fails the old bundle is renamed back; when the new bundle in
  place fails its check it is moved to `refused/` and the old one
  renamed back (`refused/` is removed after a working undo). No input
  acts from the moment the swap begins.
- **Limits, stated.** (1) When the swap failed and the old bundle could
  not be put back, or Garim cannot tell what is at the installed path
  (the swap's worker ended without an answer, or the undo could not
  read the path), a last window stands with no time limit: reader
  starts stay blocked and the tray is gone until the user closes it; a
  logout or a system Quit that arrives as a close request there is
  cancelled like any close, so it waits for the user. An app that opens
  Garim Camera meanwhile gets the extension's "not running" frame.
  (2) A test-only hook (`told_unseal`) is compiled into the product, as
  two earlier ones are: the repository's source scan refuses
  `#[cfg(test)]` on a field; nothing in product code sets it.
- **Reviews.** The design: five red teams. The implementation: one
  blocker (a pending press after an earlier failed attempt showed the
  earlier version as "installing" for up to 38 s: a leftover record),
  fixed and read again; a mutation round of 48 faults (40 caught, one
  after a helper was strengthened, six given new tests, one not
  observable). CI found five tests that read the driver's bound from
  the host, which is zero off macOS; the bound became a value of the
  install's seam and the zero case is pinned on every system. The
  privacy reviewer: no blocker.

### Amendment, 2026-12-19: the unattended update (slice G9e): what was left open, decided

The maintainer on 2026-12-19: the automatic download starts at once
after a check that found a newer version, except where it could not be
installed; the button 지금 설치 stays at Ready with the setting on;
nothing is told ("셋다 추천대로"); and, shown the rule sentences in
plain words, "응". Decided here with the precedents read at source
(Sparkle 2.x `47be06c3` and `ab7d71291238`; Firefox `2161b67e` and
`c2d0c09e1578`, `toolkit/mozapps/update/UpdateService.sys.mjs`;
electron-updater 6.8.9 `bed3a9c4`; Zed `cb38974d`; VS Code `b03a339a`;
Tailscale `7e37d321`):

1. **When the download starts and when it is withheld.** Sparkle and
   electron-updater download at once after a check; Firefox does too
   but withholds the download when the update cannot be applied
   (`getCanApplyUpdates`). Garim follows Firefox, further: withheld
   while any lasting condition of an install fails, since Garim never
   asks for a password.
2. **A failed automatic download.** Sparkle, electron-updater and Zed
   do not retry; the next scheduled check is the retry. Firefox alone
   retries socket errors and turns to the user after two failed
   attempts. Garim: never repeated by itself; the next check that finds
   the version is the next attempt; the button 지금 설치 stays beside
   the line (the coordinator, 2026-12-19, by the maintainer's reason for
   the button at Ready).
3. **The extension's state without a press.** No other updater has such
   a gate; the general question (is a gate outside the process read
   fresh at the moment of a silent install, and what if no answer
   comes) is answered alike by Firefox (its no-window timer reads the
   update's state, write access and the windows afresh; a failed gate
   means no restart), Sparkle's installer (gives up after 8 s without
   an answer) and VS Code (a blocker that does not answer in 10 s
   counts as blocking). Garim: one fresh read asked when the five
   minutes are full; no answer within its bound begins nothing.
4. **A set-up request alive or a loop ending at that moment.** VS Code's
   unattended restart does not wait inside an attempt; it looks again
   after a minute. Firefox's timer (`RestartOnLastWindowClosed`, prefs
   `app.update.noWindowAutoRestart.enabled` and `.delayMs` 300000,
   macOS only) is cancelled by a window opening and starts from zero.
   Garim: no waiting phases on the unattended path; a condition that
   does not hold starts the five minutes anew.
5. **After a postponement.** Firefox, VS Code and Tailscale try again in
   the same run with no cap. Garim: again after the next full five
   minutes, no cap; a FAILURE, unlike a postponement, is not repeated
   in the run (VS Code remembers a failed version likewise).
6. **A newer version found while an older one rests ready.** Sparkle
   and electron-updater discard the ready one; VS Code keeps it until
   the newer is verified; Firefox, for a complete update, fetches
   nothing more until the ready one is installed. Garim follows
   Firefox's rule for a complete update, the only kind it has.

Also decided in the design: Garim's own restart is held while an
install is in hand (without it the restart could fire in the pass a
sealed install is ended, with its worker still writing). Stated limits:
a locked screen does not hold an unattended install back; metered
networks are not detected; after an install that failed with the
"start Garim again" answer a Garim left running stays on its version
until it is started again, also when a newer one appears (the line
shown promises a restart, and Garim does what it says; after a wrong
file, or a refused bundle whose unpacked copy was cleared away, only
that version is barred and a newer one is fetched and installed in the
same run); while the restart is held for a worker that never answers,
nothing is shown and no loop starts until Garim is quit: a bound on
the install's worker jobs is a follow-up. A gate before the release
that first carries this: a person's look at the real screen
(`docs/release.md`), and inside the slice a measurement that a hidden
Garim's passes stay under five seconds apart on a Mac with default
energy settings.

### Amendment, 2026-12-21: Windows updates inside the application

Entered by the coordinator as this ADR's owner, on the maintainer's
words of 2026-12-21 quoted below, from the UI lane's closed plan and
design of the update path on Windows (`windows-update-path-plan-9.md`,
`windows-update-path-design.md`, both in the maintainer's notes
directory) and the Windows lane's Setup-side texts and notes
(`win-update-setup-adr-texts.md`,
`windows-update-setup-side-2026-12-21.md`). Section 1's "Windows and
Linux keep the manual check" no longer holds for Windows; Linux keeps
it.

**The maintainer's words, 2026-12-21, verbatim, each with what was
asked.**

1. Asked how Windows updates (tell and open the releases page,
   recommended; or install from inside Garim): "2. 일단 깃헙에서
   자동으로 받아서 설치하게로만 러프하게 구현하고 나중에 서명들어가면
   제대로 하는걸로 하자. 사용자 편의성은 그대로 유지".
2. Asked what "자동으로" covers (with the setting on, an installed
   release build checks and downloads by itself, and the install is one
   press because Windows raises its own prompt): "1. 설치도 최대한
   무클릭. 어쩔 수 없는것만 남김.". So nothing of Garim's own needs a
   press; Windows' elevation prompt stays.
3. Asked the default of 자동 업데이트 on Windows, with three choices
   and the cost of "on" (an unsigned build connects, downloads and
   raises the elevation prompt without the user ever having been
   asked): "켜짐". A missing value counts as on; a value that cannot be
   read counts as off.
4. Asked whether an unpressed attempt is made once per version, the
   version stored in the settings file: "2. 응". Asked for two to four
   new `unsafe` exceptions (the direction; their sentences are shown
   before the merge): "3. 응 괜찮아".
5. Told of a notice line of 8 seconds before Windows' prompt: "1.
   알았어", read as understood and as the recommendation taken, and told
   back so.
6. Asked about the release notes: "4. 그정도까지 빡세게 해야해? 적당히
   안써도 될 것 같은데". The download page states the facts in short;
   the full account of who could abuse the unsigned path stays in this
   ADR and in the plan.
7. On the first Windows release, earlier that day: "윈도우 첫 릴리즈는
   서명없이".
8. On a real Windows PC: "실제 윈은 일단 현재 상황에서 최대한 할 수
   있는것만 하고 추후에 내가 별도 pc에서 테스트할게".

**Two pieces.**

- **Piece A (designed, being built): the pressed install.** The
  manifest gains a table per target: `windows-x64` and `windows-arm64`
  beside `macos-arm64`, each with the Setup file's name (ending in
  `.exe`, the same character rule as the zip's), size and SHA-256. A
  build reads its own target's table; an x64 build under emulation on
  ARM64 Windows reads `windows-x64` (the Windows lane's Setup notes add
  that the x64 Setup refuses an ARM64 machine, `ArchitecturesAllowed=x64os`,
  so Setup cannot have installed such a build there). [Settled
  2026-12-21 by the two lanes: Garim does not look at the machine's
  architecture; it reads its own build's table. The in-app install is
  offered only to a release build in its installed place, so it is never
  offered to an x64 build on ARM64 Windows by Setup's doing. If someone
  puts an x64 build under Program Files there by hand, a press downloads
  the x64 Setup, Setup refuses the machine at its start (exit code 1,
  ADR-0027; not yet measured for a quiet run), and Garim says the update
  was not installed and shows the releases page's row, where the ARM64
  Setup is.] On Windows a
  version is found by a press of "Check now", as today; a press of
  Install downloads the Setup file the signature-verified release file
  named, into `%LOCALAPPDATA%\me.netwalk.garim\update`, checks its size
  and hash, and goes on to Setup under the conditions a pressed download
  goes on under on macOS (the amendment of 2026-12-17 (third)); else the
  file rests at Ready and a press starts Setup. Right before the start
  the file is hashed AGAIN, on a thread of its own, through a handle
  that shares only reading and is kept until Setup's first process has
  ended. Garim then makes a new named event, starts Setup with
  `/SILENT /SUPPRESSMSGBOXES /NORESTART /GARIMUPDATE=<event>
  /GARIMHOST=<its process id>`, stays running, serves readers and shows
  that Windows will ask for approval. Setup, approved at Windows'
  prompt, makes its refusals, sets the event ("close now"), and Garim
  closes itself unless it sees a known count of readers above zero.
  After Setup has set the event, it starts `garim-app.exe
  --update-outcome=<installed|in-use|failed>` at its end as the
  original user, and that Garim opens on the Version screen with one
  sentence for the outcome. A press is refused while a known count of
  readers is above zero, and only in a release build that runs from
  under Program Files (read from Windows' `ProgramFilesDir` value in the
  64-bit view, as the filter reads it, ADR-0021); a copy elsewhere is
  told a newer version exists and offered the releases page. One press
  stores the version as tried (below). NOTHING happens by itself in
  piece A.
- **Piece B (designed; not built [2026-12-24: built by #893; live on Windows only from #622, see the bracket at the end of this list]): by itself.** The guard: the setting
  자동 업데이트, on by default (item 3), and an update handle that is
  built with what allows an unasked check: on macOS the check of its
  own signature, as before; on Windows a release build that runs from
  its installed place (under Program Files, as in piece A); on Linux
  never. With any of these off nothing connects or starts unasked. The
  schedule: macOS's (section 6 and its amendments), with the download
  by macOS's rule ("neither spent nor already tried for that
  version"): on Windows a version that is the stored one (below) is
  not downloaded by itself again, nor is one when the stored value
  cannot be read. A download begun by itself that still waits for the
  sweep is dropped when the setting goes off. An automatic download
  waits for the
  update directory's sweep, as a pressed one does, and never stands in
  for a pressed one's sweep.
  Before Setup is started unasked, Garim says so: **the notice row**,
  one row drawn over the preview on the main screen, 8 pt under the
  status badge, with the sentence "Installing {version} in a moment."
  (a draft; it does not say that the install has begun, because a
  notice can still be broken) and one button, "Skip this version". It
  is never drawn over the badge, over a strip at the preview's bottom
  edge or over a panel of the preview, and only when it has room above
  the strip (measured in the layout tests' rig on 2026-12-21: the row
  60 pt of the preview's 218.25, the tallest strip leaving 37 pt
  between; the window has 30.75 pt of free height, which is why the
  row is not beside the preview). The cost: for its 8 drawn seconds
  the user cannot check their own face in the preview under the row;
  the badge above and the strip below still tell; nothing of what is
  sent changes. The maintainer, 2026-12-21, said "응" to the row over
  the preview AT ITS TOP EDGE, shown with a sketch and the sentence
  "8초 동안 미리보기의 위쪽 띠가 가려집니다 … 상대방에게 나가는
  영상에는 영향이 없습니다". The row was then moved 8 pt under the
  badge (18 % to 46 % of the preview's height, where a face usually
  is). That lower place and its cost were told to them the same day
  and they have not answered. By the coordinator's decision the work
  goes on with the row under the badge. An objection reopens the row's
  place as a design change (the badge's place, or the window's
  height: the top edge is where the badge is, and beside the preview
  there are 30.75 pt), and the pull request that builds it names the
  point open and waits on it.
  **The chance:** at most one notice per showing of the window,
  decided at that showing's first drawn pass with the input focus,
  whatever screen is shown then; a notice begins only on the main
  screen. A start of Garim whose window is first drawn with the focus
  raises none (the update directory is swept at start and the first
  check comes 30 seconds in, so nothing is ready then); a window shown
  at a start without the focus keeps its chance until it is first drawn
  with the focus, so that a notice is never spent on a window nobody is
  looking at; none for a window
  that was only minimised and restored; a window left open raises
  nothing until it has been hidden and opened again.
  **The conditions** (every condition of a press: the installed
  place, a release build, a file ready, no Setup of this Garim
  running; the setting on; the stored value readable and not this
  version; the window shown on its main screen with the input focus
  and not minimised; the session not locked (as the lock watch reads
  it: ADR-0012's amendment of 2026-12-03; a lock the watch cannot read
  is not seen); none of Garim's own dialogs open; no panel in the
  preview; room for the row; a count of readers that is known, zero
  and no older than the watch's own bound,
  `garim_vcam::reader_count_stale_after()`, 2 seconds on Windows,
  #875) are asked at the notice's beginning and
  at every drawn pass of its 8 seconds; when one fails the notice goes,
  nothing is started and nothing stored, and no second sentence says
  so: the Version screen shows the version ready.
  **The stored version:** before an unpressed start the version is
  stored in the settings file (`update-tried`) and read back. An
  unpressed start is not made for the version that is the stored one,
  whatever its end was (a refusal, a failure, a decline at the prompt,
  "Skip this version"); any other stored version does not hold a start
  (the two are never compared for order); a press still installs it.
  A version whose store or read-back failed, at a start or at a skip,
  is not started by itself again in that run, nor downloaded by
  itself.
  **Limits of this piece:** one value is stored, so a version tried,
  then a later one tried, then a release that goes back to the first,
  gives the first a second unpressed attempt; a settings file that
  could not be parsed and was rewritten by the user's own save has
  lost the stored value; a "Skip this version" whose store fails is
  not remembered across runs (within that run the version is not
  started by itself again); the 8 seconds run also in a window that
  another window covers; a user who only minimises Garim and never
  hides it gets no notice; the drawn time counts a gap between drawn
  passes only within the keeper's pass lease. The notice's 8 seconds
  are fixed; with signing they follow the system's notification
  duration, at least 8 seconds. An element with an action that acts when its time runs
  out departs from current practice (Material's snackbar with an
  action does not time out; WCAG 2.2.1 accepts a time limit the user
  can turn off beforehand): what answers it is the setting, which
  turns the whole thing off. The lock is read by the lock watch,
  which looks once a second: a lock in the notice's last second may
  not stop the start (the user has then seen the notice for more than
  seven seconds). A running screen saver and Windows' own secure
  desktop do not read as locked; a Remote Desktop disconnect reads as
  locked; a reconnection to the same session is not measured.

**The new `unsafe` exceptions** (item 4): two, both in piece A, in
`garim-app`'s `platform` module: the registry read of
`ProgramFilesDir`; making, waiting on and closing the update event. The
event needs no access list (measured, below), and the notice's length is
a fixed constant, so the other two that were asked fall away. Their
sentences in `rust.md` come with the pull request that builds them.

**A second argument a release build accepts.** Section 3 (b) says release
builds accept no `--self-check` argument "and none is added".
`--update-outcome=<token>` is accepted by a release build on Windows: it
is how Setup tells the restarted Garim what happened. The token is 1 to
32 lowercase letters and hyphens and must be the only argument; three
are known, a well-formed unknown one gives a general sentence, nothing
else travels and no outcome runs a file found on disk. A start that
carries a token and finds Garim already running exits quietly, without
asking the running one to show its window. A forged token start can show
an untrue sentence: a stated limit.

**Where Windows differs from sections 2, 3 and 7, said plainly.** Until
Setup is signed, the release file's signature is the ONLY check of the
Setup on Windows: there is no counterpart of section 3 (b) (macOS has
the system's signature check of the new app as a second), and "a release
build" proves nothing about who built the file. So on Windows section
2's sentence does not hold: a manifest alone, once signed, decides what
is installed. The stated limits, from the plan and the Setup notes:

- Whoever can get the release system to sign a manifest can have a
  program run with administrator rights on every Windows PC on which the
  user approves the prompt.
- A program already running as the user can get administrator rights
  behind a prompt Garim raised: by a library planted beside Setup in the
  update directory, which the user can write (Inno's own defence against
  it was not read); the held handle closes the swap of the Setup file
  itself between the second hash and the elevated restart for the
  running Garim's own start, and closes nothing else. Such a program can
  also make the prompt appear (it can ask Garim to show its window, and
  with piece B a shown window is what leads to the notice). The prompt
  says "publisher not verified" for an honest update too, and comes at
  every update.
- With piece B the prompt can come during a call: on Windows no record
  of a reader reads as a known zero, so a meeting that has chosen Garim
  Camera with video off, a call on the physical camera, or one about to
  start read as zero. What the rule gives is that it does not come while
  a program is being fed Garim's picture.
- The update mode exists only for a Garim not started elevated, on a
  machine with account control on, and not under the built-in
  Administrator account: Setup takes the mode only when it has a
  non-elevated first process; otherwise it behaves as started by hand
  and refuses (`in-use`, the host's own file held), and Garim tells the
  user to run the installer. A standard user who approves with another
  account's password cannot update this way (inferred, not measured).
- A reader that takes a filter after Setup's last check: if it comes
  after the probe and before Garim has closed, the install is refused
  `in-use` after Garim has closed (the meeting saw "Garim is not
  running" meanwhile; a Garim the filter started for that reader [2026-12-24: stale: the
  filter does not start the host (#619); from #622 it is a Garim already
  running that starts a loop for the reader] usually
  holds the instance lock, so Setup's token start exits quietly, the old
  version runs and nothing is said); if it comes during the copy, Inno
  retries for about four seconds and stops with exit 5, and Setup starts
  Garim with `failed`.
- [2026-12-24, found by the red team of #622's plan and read in the code,
  not run: until #622 the three conditions that rest on the count of
  Garim Camera's readers were never live on Windows. Without reader
  demand the loop's source gives no count there, the keeper's copy is
  never written, and "known, fresh and zero" never holds: Garim never
  started Setup by itself; a press of 지금 설치 was never held back for
  a reader; and Setup's signal always closed Garim, also while an
  application read Garim Camera (that application then got the filter's
  "Garim is not running" frame). True of v0.0.8, whose notes were
  corrected that day. With #622 the count exists with no loop and the
  three are live. They are not yet seen: the old version is the one
  that starts Setup, so they can first be seen at a release newer than
  a build that has #622. One more consequence the list above does not
  say: a program that has the filter loaded without reading counts as
  zero; Garim then starts Setup, Setup refuses in use (exit 7, before
  its close signal), Garim keeps running, and that version is stored as
  tried: it is not started by itself again, and a press still installs
  it. Entered by the coordinator; wording to be reviewed by the
  maintainer.]
- **An announced install that did not happen is said on the main screen
  (2026-12-23; #927).** When an install Garim announced by its notice did
  not happen and Garim still runs, the strip under the picture says that
  the update was not installed, until the user closes it or the Version
  screen has shown its line for that version to a focused, unlocked
  window; nothing of it is stored. Windows only; the fact that a start was
  Garim's own lives in the run's state and is never stored. (Worded by the
  UI lane; entered by the coordinator; wording to be reviewed by the
  maintainer.)
- **A copy that stops part-way is not undone on Windows.** Inno's
  roll-back undoes what that run created and does not restore files
  already replaced (the Windows lane's reading, not confirmed at
  source); the filters come first in Setup's file list, so a stop at the
  second filter after the first was replaced can leave a mix of
  versions. So this ADR's driver "a swap that fails must leave a working
  Garim or none, never a broken one" does NOT hold on Windows. What the
  user is told: Garim is started with `failed` and says that the update
  did not finish and that the installer is to be run from the releases
  page; if the mixed files do not start, nothing is said and the user
  runs Setup.
- A Setup that is killed or crashes after it has set the event leaves no
  Garim running and no word. A Garim that only closed slowly past
  Setup's 30-second wait is started with `failed`; one that holds the
  lock through the token start's retries (about 3.5 s) and ends after
  them leaves no Garim until it is started again.
- If the user quits Garim while the prompt waits and approves later,
  Setup installs and starts no Garim (it starts one only after it set
  the event); a reused process id can turn that into `host-not-asked`
  with nothing said.
- Smart App Control, where it is on, may block the unsigned Setup; the
  start then fails and Garim says the update was not installed.
- Every Setup exit other than 0 and 7 reads as "not installed" (a
  second Setup refused by its mutex: 1; the consent program ended from
  outside: 1, measured; a cancel: 2 by Inno's source; a copy stopped:
  5). The version stays stored.

**What Setup does** is in ADR-0027's brackets of 2026-12-21 (the update
mode, the session check, the three refusal tokens, the Inno Setup
versions), and **the update event** in ADR-0010's bracket of that day;
they are not repeated here.

**The files and the directory.** The update directory on Windows is
`%LOCALAPPDATA%\me.netwalk.garim\update` (the cache directory under
Garim's bundle identifier, as on macOS). It holds the Setup file under
its signed name and its `.part` while it downloads, created new (an
existing file is refused); it is emptied by deleting the files that
match the target's name rule, never by renaming, at each start that
opens the window and again before each download; an emptying that fails
skips that one download only. One key is added to the settings file,
`update-tried`, written only by the updater and never by a save of the
user's settings: a trace of update activity on disk. Nothing else is
written. Garim starts Setup and nothing else; it does not start it
inside a job that ends its processes when Garim exits.

**Measured in the Windows lane's guest, 2026-12-21** (Windows 11 ARM64,
build 26300, an Insider build; one measurement each unless said):

- An elevated process of the same user opened, with `EVENT_MODIFY_STATE`
  alone, and set a `Local\me.netwalk.garim.update-<32 hex>` event that a
  medium process of an administrator account had made with default
  security; the maker's wait returned. Another account was not
  measurable there.
- With the starting process holding the Setup file open for reading,
  sharing only reading, for the whole run: Setup started, restarted
  itself elevated, installed, exit 0.
- While Setup runs from a user-writable folder, a same-user program's
  DELETE of its file is refused, a write over it is refused, a RENAME
  succeeds.
- The loader lived until the elevated install ended and returned its
  result (0 after 14 s; 7 for a refusal), with approval set to no
  prompt.
- With a scratch Inno script, `ExecAsOriginalUser` from Setup's last
  step ran the program as the same user at medium integrity when Setup
  had restarted itself from a non-elevated process, and at high
  integrity when Setup was started already elevated (the difference the
  mode's condition exists for); a custom `/NAME=value` switch survives
  Setup's elevated restart.
- The elevation prompt came at once with the asking program in front
  (the consent program after about 1.7 s, the secure desktop about 0.5 s
  later) and with Notepad in front (about 2.6 s and 3.8 s); nothing was
  approved. The consent program ended from outside: Setup's first
  process returned 1.
- A scratch Setup waiting 20 s under `/SILENT`: Windows' hung-window
  test said "not responding" from about 5 to 9 s on, while nothing on
  screen changed, also after two clicks injected from an elevated
  process.
- Today's x64 host under emulation, no camera, asked to close: it ended
  2.8 s later, exit 0 (one run).

**Rows that need a person at a real PC** (the maintainer's separate PC,
item 8): the exit code after "No" at the prompt; a person's click or
drag on Setup's window while it waits; a prompt approved by the same
user, and as whom Garim is then started; approval with another
account's password. Not measured and relied on, in the plan's list:
exit codes 2 and 5 and the suppressed boxes' defaults (source only); the
roll-back's reach; the host not holding its filters while capturing;
the host's worst exit time with a camera and a reader; how late Windows
releases a dead process's instance lock.

[0.1.0's manifest has no `windows-arm64` table.] [For Windows the signed
hash is `windows-setup`'s `setup_sha256`, compared by `release-files` and
`attach`, given to `sign-update.yml` as `setup_x64_sha256`;
`docs/release.md`.] (These two brackets entered by the coordinator on
2026-12-21; wording to be reviewed by the maintainer.)

(Entered by the coordinator; wording to be reviewed by the maintainer.)

## Pros and Cons of the Options

### 1. Check and tell only (A)

- Good, because it needs a fraction of B (item 7).
- Bad, because the maintainer chose B (items 2 and 7).

### 2. Ask at first run

- Good, because Sparkle (second launch) and KeePassXC ask first (note,
  B2).
- Bad, because the maintainer chose default on, as OBS, Signal and
  Firefox do.

### 3. B, on by default (chosen)

- Good, because the maintainer chose it (items 2 and 7).
- Bad, because every Garim connects about daily, and the swap is the
  largest new failure surface in 0.1.0 (Consequences).

### 4. Key 2 only

- Good, because CI could then not produce a manifest Garim accepts.
- Bad, because the maintainer declined it (item 4).

### 5. No signature check of the new app (Tauri)

- Bad, because the GitHub log-in alone could then put any app on every
  user's Mac; the maintainer chose the check (item 6).

### 6. Install on quit (Sparkle)

- Bad, because a tray app is rarely quit (revisited with ADR-0012's rule
  2, section 7).

### 7. A helper process for the swap (Sparkle, Squirrel)

- Bad, because it is not needed, and it would need its own signing.

### 8. The disk image as the update file

- Bad, because it needs `hdiutil`.

### 9. A Rust archive library (Tauri)

- Bad, because new dependencies.

### 10. Sparkle itself

- Bad, because it is a framework with its own key scheme and windows.

## More Information

Relates to ADR-0003 (distribution), ADR-0010 (what may leave the
configuration directory), ADR-0012 (the extension's replacement and the
restart, amended by R5) and ADR-0026 (the manual check, superseded in
scope). Garim's release arrangements and the two public update keys:
`docs/release.md`; the release workflow: `.github/workflows/release.yml`;
the updater: `crates/garim-app/src/updater/`.

The precedents, with the file and line of each claim, the quotes, where
the projects disagree and what was not verified:
`research_notes/automatic-update-precedents.md`. The sources this ADR's
decisions lean on, at these commits:

| Project | Commit or date | Licence | Leaned on by |
| --- | --- | --- | --- |
| [sparkle-project/Sparkle](https://github.com/sparkle-project/Sparkle/tree/ab7d71291238) (tag 2.10.1) | ab7d71291238 | MIT-style (its LICENSE) | 3 (b), 3 ORDER, 5, 6, 7, R3, 8, 9, 10 |
| [sparkle-project/Sparkle](https://github.com/sparkle-project/Sparkle/tree/57b57fe39c54) | 57b57fe39c54 | as above | 9 (newer only) |
| [Sparkle's documentation](https://github.com/sparkle-project/sparkle-project.github.io/tree/961b2683a383) | 961b2683a383 | (not recorded) | 5, 6, 7 |
| [Squirrel/Squirrel.Mac](https://github.com/Squirrel/Squirrel.Mac/tree/4ad097499fab) | 4ad097499fab | MIT | 3 (b), 5, R1, R3, 8 |
| [tauri-apps/plugins-workspace](https://github.com/tauri-apps/plugins-workspace/tree/dbddc283052e) | dbddc283052e | MIT/Apache-2.0 | 3 (a), 5, R1, R3, 9 |
| [tauri-apps/tauri](https://github.com/tauri-apps/tauri/tree/96a0dd931573) | 96a0dd931573 | MIT/Apache-2.0 | R4, R6 (the amendment of 2026-12-12) |
| [mozilla-firefox/firefox](https://github.com/mozilla-firefox/firefox/tree/c2d0c09e1578) | c2d0c09e1578 | MPL-2.0 (ideas only) | 3 (a), 6, 7, R3, R5, 8 |
| [signalapp/Signal-Desktop](https://github.com/signalapp/Signal-Desktop/tree/9ba3cfacff19) | 9ba3cfacff19 | AGPL-3.0 (ideas only) | 3 (a), 6, 8, 9 |
| [chromium/chromium](https://github.com/chromium/chromium/tree/7de1c8e612b0) | 7de1c8e612b0 | BSD-3-Clause | 6 |
| [google/omaha](https://github.com/google/omaha/tree/c3e428cce2af) | c3e428cce2af | Apache-2.0 | 3 (a) |
| [theupdateframework/specification](https://github.com/theupdateframework/specification/tree/e2bc7d83d074) | e2bc7d83d074 | (not recorded) | 3 (a), 9 |
| [mullvad/mullvadvpn-app](https://github.com/mullvad/mullvadvpn-app/tree/07e0df24d894) | 07e0df24d894 | GPL-3.0 | 3 (a), 9 |
| [exelban/stats](https://github.com/exelban/stats/tree/8f748c2f34be) | 8f748c2f34be | MIT | 3 (b), 7 |
| [rxhanson/Rectangle](https://github.com/rxhanson/Rectangle/tree/99bfa5487867), [MonitorControl](https://github.com/MonitorControl/MonitorControl/tree/7cfe64500d19), [p0deje/Maccy](https://github.com/p0deje/Maccy/tree/4f63376667ef) | as linked | (see the note) | 7 |
| [obsproject/obs-studio](https://github.com/obsproject/obs-studio/tree/069b13f5a7b5), [keepassxreboot/keepassxc](https://github.com/keepassxreboot/keepassxc/tree/2bc4c186808a) | as linked | (see the note) | 10, option 2 |
| Apple, [WWDC22 session 10096](https://developer.apple.com/videos/play/wwdc2022/10096/); "Customizing the notarization workflow"; `NWPath` | read 2026-12-11 | | 3 (b), 5, 6, 7 |

## Amendment, 2026-12-28: a start by a camera reader and the update (the revisit of 2026-12-12's trigger)

Status: (entered by the coordinator on 2026-12-28 on the maintainer's word of 2026-12-27, "최대한 다 구현하고 공개"; wording to be reviewed by them).

"A revisit trigger" above said that when a start by a camera's use is
built, a check 30 s after such a start would tell GitHub when calls
begin, and that this section and section 6 are decided again then. It is
being built (ADR-0012's amendment of 2026-12-27). Decided:

1. **A start by a camera reader asks nothing and fetches nothing while
   its window has never been opened by the user.** No check, no download,
   no unattended install's clock. About 30 seconds after the user first
   opens the window it asks once, as any start does 30 seconds in; from
   that moment the run is an ordinary one for every rule of this ADR.
2. **It does not sweep the update directory while its window has never
   been opened;** when the user first opens the window it sweeps once,
   before any other act of the update (every later rule of the update
   rests on "the start's sweep clean"). This replaces the sentence of the
   amendment above that "the start caused by a camera's use does NOT
   sweep" because it "exists to end at once": it no longer ends at once.
3. **An unattended install is not begun by such a run** before its window
   was opened (it has no check and no ready file of its own run; a file
   left ready by an earlier run is not installed by it).

What this costs, stated: a user who only ever lets readers start Garim
and never opens its window is told of no update, and gets none, until
they open it. "Install at quit", which the trigger named as the natural
moment (Sparkle), is not built: a quit 30 s after the last reader would
then replace the application between two calls without a word; it can be
decided later with its own precedents.

Why: the check's time would otherwise follow the start of every call,
which is the one thing the request must not tell (it carries nothing
about the user; its timing would). Narrower than before; nothing new is
sent.

- **Amendment, 2026-12-29: a fourth outcome value from Setup.** The sentence above that Setup starts Garim with `--update-outcome=<installed|in-use|failed>` named a closed set of three. With ADR-0032 Garim has a capture process, and Setup's probe of `garim-app.exe` after the host has gone can find that file held by Garim's own process (a capture process whose thread is inside a driver request that does not return; or a Garim that a camera reader started in those seconds). `in-use` is then shown as "a program was using Garim Camera", which is false, and `failed` as advice that meets the same refusal. So Setup sends `held-by-garim` when Garim is AMONG the holders at its last probe (also when another program holds a file too: the general sentence is still true then). The app needs no change: a well-formed value it does not know is shown by its general sentence ("The update did not finish."), as ADR-0029 records; a sentence of its own for this value may follow. Nothing installed or registered changes. Not built at this writing: the Windows lane's installer task, with its own six stages. Known beside it and not changed by it: the uninstaller's and a hand-run Setup's sentence "Garim is open. Quit it from its tray icon and try again." is wrong in the rare state in which only a stuck capture process is left (there is no tray icon). (Entered by the coordinator; wording to be reviewed by the maintainer.)
