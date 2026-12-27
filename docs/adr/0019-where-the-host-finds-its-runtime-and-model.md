---
status: "accepted"
date: 2026-12-01
decision-makers: [maintainer]
consulted: []
informed: []
---

# The host finds the ONNX Runtime library and the model inside its own installation, at fixed places beside the executable

## Context and Problem Statement

`garim-vision` loads the ONNX Runtime only from an absolute path
(ADR-0007) and the model from a path it is given. In development the
paths come from a test variable and the source tree. Nothing says where
a shipped host finds either file, what it does about a file that was
replaced, or what `Garim.app` must contain for macOS to ask for the
camera. `garim-app`'s `main` cannot be written until this is decided
(phase 2, part 2). ADR-0003 decides direct distribution and ADR-0009 the
architectures; neither gives a layout.

## Decision Drivers

- Invariant 3 and ADR-0007: the library is loaded by absolute path and
  never by search order or from an environment variable.
- A signed installation must stay valid: code in code places only.
- No new tool or dependency where an existing build file does the job.
- The camera prompt must be attributed to Garim, not to a terminal.

## Considered Options

1. **Fixed places relative to the executable, per system; nothing else
   is searched.**
2. A search list (an environment variable, then beside the executable,
   then system directories), as the Cap project does.
3. The model compiled into the binary (`include_bytes!`), the library
   beside the executable.

## Decision Outcome

Chosen option: "1", because one place per file is the only form in
which "loaded by absolute path" cannot be redirected; option 2's
variable and system directories are the search ADR-0007 forbids;
option 3 moves the model out of `models/`, where the licence check and
the manifest's hash look for it.

Places, resolved from `std::env::current_exe()` (canonicalised):

| System | Runtime library | Model |
| --- | --- | --- |
| macOS | `Garim.app/Contents/Frameworks/libonnxruntime.dylib` | `Garim.app/Contents/Resources/models/yunet/…onnx` |
| Windows | `onnxruntime.dll` in the executable's directory | `models\yunet\…onnx` under it |
| Linux | `../lib/garim/libonnxruntime.so` | `../share/garim/models/yunet/…onnx` |

- macOS follows Apple's "Placing content in a bundle" (dylibs in
  `Contents/Frameworks`, data in `Contents/Resources`; code places hold
  only code) and obs-backgroundremoval 1.1.13
  (`cmake/FetchOnnxruntime.cmake` L56-67). Windows follows Microsoft's
  "Dynamic-link library security" ("specify a fully qualified path").
  Linux is the `usr/bin`, `usr/lib`, `usr/share` layout of AppImage and
  of distribution packages; the binary holds no absolute path.
- **A development build** takes both paths from the command line
  (`--onnxruntime <absolute path> --model <path>`), accepted only by a
  build with debug assertions. No environment variable names either
  file in any build. On Windows the library's path is refused before
  the load when it is written with `/` (the error's kind is
  `before-load`; amendment of 2026-12-08 below). With the Mask style's
  hold on, a start without `--landmark-model` shows a neutral first
  frame and then blurred faces with the "unavailable" strip under the
  default style (`a_missing_landmark_model_sends_neutral_once_then_blurs_every_face`,
  `crates/garim-app/tests/pipeline.rs`). (Entered by the coordinator on
  2026-12-09; wording to be reviewed by the maintainer.)
- **Integrity.** The host computes the model's SHA-256 before loading it
  and refuses a file whose hash differs from the one compiled in from
  `models/MANIFEST.toml` (`Fatal`, neutral output, reported). The
  library is covered by the platform's signature (the macOS bundle seal,
  Authenticode with the installer) and is not hashed by the host. [Not
  for the first Windows release: unsigned, maintainer 2026-12-21;
  ADR-0027. Entered by the coordinator on 2026-12-21; wording to be
  reviewed by the maintainer.]
  Precedent is thin: obs-backgroundremoval and Cap check hashes at build
  or download time only and rely on the package at run time; Garim adds
  the model check because the file is small and the hash already exists.
- **The macOS host is `Garim.app`'s main executable.** It replaces the
  command-line container tool, as `platform/macos/README.md` already
  says of lane B1. The bundle's `Info.plist` gains
  `NSCameraUsageDescription` (text through `i18n`, with A4) and the
  hardened-runtime camera entitlement. The bundle is assembled by the
  existing CMake project in `platform/macos/`, which already writes the
  `Info.plist`; no bundler crate is added.

### Consequences

- Good, because the absolute path the loader needs has one source.
- Good, because a replaced model is refused before it is run.
- Bad, because a development run needs two arguments, and the Linux
  layout fixes the package shape before phase 5 chooses the formats.
- License consequence: `sha2` (MIT OR Apache-2.0) becomes a dependency
  of `garim-app` for the model's hash; `license-auditor` confirms it.

Accepted with this ADR (maintainer, 2026-12-01): the hash check and
its dependency; that a bare binary started from a terminal on the Mac
has its camera request charged to the terminal ("responsible process"),
so development runs prompt for the terminal, not for Garim;
`privacy-invariants.md` gains a sentence allowing the host to read
these two files from its installation.

### Confirmation

- Unit tests of the path resolution for each system's layout, from a
  given executable path (no file access).
- Tests: a model with one byte changed is refused and the output is
  neutral; a release build ignores the development arguments.
- The release check opens the built bundle or archive and asserts both
  files are at their places and nowhere else.

## Amendment, 2026-12-02: the Linux camera helper

The helper's program is to lie beside the host's (`garim-camera-helper`
in the executable's directory), and the host is to name it from there
and from nowhere else: not from an argument, a variable or the
settings file (the app's `install` module, with the setting itself;
not built yet).
Its autostart entry is not installed: the host writes it when the user
turns the start by a reader on and removes it when they turn it off
(ADR-0022). Garim has no uninstaller; a package's removal leaves a
user's entry behind, which starts nothing once the helper's program is
gone (`TryExec`).

## Amendment, 2026-12-05: the landmark model (ADR-0024)

The face landmark model that ADR-0024 adds is found and checked as the
detector's model is: it lies beside it in the installation, at the place
this ADR fixes for models, and the host refuses a file whose hash differs
from the one compiled in from `models/MANIFEST.toml` before it is used.
The packaging scripts carry the file from the slice that first loads it;
until then nothing is added to a package. Accepted with ADR-0024
(maintainer, 2026-12-05).

Note, 2026-12-05 (the coordinator; wording to be reviewed by the
maintainer): "the slice that first loads it" is slice S1d as a whole. It
is built as two pull requests: the first makes the host able to find,
check and build the landmark model (only the self-check builds it) and
changes the packaging with it; the second makes the loop use it. No
release is cut between the two.

## Amendment, 2026-12-08: where the Windows library's own imports are searched

The host finds the ONNX Runtime library at the place this ADR fixes. The
library in turn imports Microsoft's C++ runtime (`msvcp140.dll`,
`msvcp140_1.dll`, `vcruntime140.dll`, `vcruntime140_1.dll`), which Garim
does not ship (maintainer, 2026-12-08: the installer checks that it is
installed). By the standard search order Windows would look for those also
in the current directory and on `PATH`, so a file of that name planted
there would run inside Garim. The host therefore loads the library with its
imports searched only beside it and in the system directory, and removes
the current directory from the process's search (ADR-0018's and ADR-0007's
amendments of this day).

Measured in the Windows guest on 2026-12-08 (ONNX Runtime 1.31.0,
win-arm64, CPU provider, Process Monitor 4.13): after its own load the
library loads one library by name, `DXCore.dll`, looked up directly in the
system directory; system libraries it calls bring in a few more, each
looked for in the program's directory and then found in the system
directory; creating a session and one run load nothing; nothing was
searched in the current directory or on `PATH`. Not measured: provider
libraries (Garim requests the CPU provider only), and a machine whose
system directory lacks the runtime.

What remains, stated: a module that was loaded into the process earlier (a
graphics driver, an input method, a camera vendor's component) and brought
its own `msvcp140.dll` is what ONNX Runtime binds to, whatever the flags;
the process-wide call would not prevent that either. Loading the runtime
before the window exists would close most of it and is not done in 0.1.0.
A machine whose only copy of the runtime is on `PATH` no longer runs
Garim's inference; the installer's check names the missing runtime.

## Amendment, 2026-12-11: the background model (ADR-0028)

The Selfie Segmenter (landscape) that ADR-0028 adds is found and checked
as the detector's and the landmark model's are: beside them in the
installation, at the place this ADR fixes for models, and refused before
use when its hash differs from the one compiled in from
`models/MANIFEST.toml`. Unlike theirs, a missing or refused background
model is not fatal and gives no neutral frame: the background effect
cannot run, the window says so, and a saved 흐림 or 이미지 is drawn as
having no matte (ADR-0028). The Windows
packaging and the release archives carry the file from the change that
adds it, since they carry every model of the manifest; the macOS bundle
carries it from the change to its bundle scripts that follows, which is
made before the change that first loads the model. It is built as
two pull requests, as the landmark model was: the one that adds the
model's directory and manifest entry, and the one that adds it to the
macOS bundle scripts and their check. No release tag is cut between the
two (a bundle made in between passes its check without the model, and
흐림 and 이미지 would be refused in it), and the self-check mode's
check of the background model (`--self-check`, which CI runs against the
packaged bundle) is added only after the second. This is not a check on
every start of the product: Garim starts without the model and draws
"no matte" (ADR-0028, item 5). The mode's check REQUIRES the file for an
installation: a named model that is missing, changed or cannot be built
exits 1, exactly as the landmark model does; only a development start
that names no background model prints "not checked".
Since #676 (be26829, 2026-12-12) the product also reads and hashes the
background model's file once at each start, off the frame path, only to
tell the window whether 흐림 and 이미지 can be offered; a missing or
changed file is not an error of the start (measured 5.0 and 4.5 ms in two
debug test runs on the M1; not measured in a release build). Both
statements hold: the mode's check builds the model and decides an exit
code; the start's read decides only what the window offers. (Entered by
the coordinator; wording to be reviewed by the maintainer.)
Accepted with ADR-0028 (maintainer, 2026-12-11); the sentences on which
system carries the file from which change, on the two pull requests, on
no tag between them and on the self-check are the coordinator's own,
written when the model was added (the text first accepted said "from the
slice that adds it", which is not what the macOS bundle scripts do).

## Amendment, 2026-12-14: the second background model (ADR-0028)

The multiclass selfie segmenter that ADR-0028's amendment of 2026-12-14 adds lies beside the other models, at `models/selfie_multiclass/`, and is refused before use when its hash differs from the one compiled in from `models/MANIFEST.toml`. It is optional in a way the landscape file is not: where it is missing, or refused, or the provider cannot run it, the landscape model runs and nothing is reported to the user; the window's refusal of 흐림 and 이미지 stays tied to the landscape file alone. The Windows packaging and the release archives carry the file from the change that adds it, since they carry every model of the manifest; the macOS bundle carries it from the change that names it in the bundle's list. No release tag is cut between the change that adds the model's files and that one: a macOS build from in between would pass the bundle's check without the model and run the landscape model unnoticed. Only the macOS installation layout offers the file to the pipeline until a provider is wired on another system: elsewhere the file is carried and not read. Where the layout offers the file and the file is there, the self-check checks it as it checks the landscape file (its hash and that it loads): a file that is found and refused fails the self-check, although at run time the same fault only leaves the landscape model running.

Accepted with ADR-0028's amendment of 2026-12-14 (maintainer, 2026-12-14; "응 좋아 이렇게 하면 됨").

## A2. `docs/adr/0001-license-gpl3.md`: a note line after each of the two sentences quoted above

"(Note, 2026-12-14: this does not hold for RVM's released weights, whose training data's agreement limits models trained on it to non-commercial use; ADR-0028, amendment of 2026-12-14. GPL-3.0 weights without such a limit can still be bundled.)"

## More Information

Relates to ADR-0003, ADR-0007, ADR-0009, ADR-0018 (proposed). Sources:
Apple, "Placing content in a bundle" and TN2206; Microsoft Learn,
"Dynamic-link library security"; AppImage packaging guide;
obs-backgroundremoval 1.1.13 `cmake/FetchOnnxruntime.cmake` and
`src/ort-utils/ort-session-utils.cpp`; `ort`'s linking guide; Apple,
"Requesting authorization to capture and save media".

## Note, 2026-12-02: the installer tells the Windows filter where the host is

On Windows the installer writes the host executable's full path to
`HKEY_LOCAL_MACHINE\SOFTWARE\Garim`, value `HostPath` (`REG_SZ`), sets the
key not to be virtualized (`REG_KEY_DONT_VIRTUALIZE`), and installs into a
directory that carries no low integrity label (a program whose file is
labelled low starts at low integrity whoever starts it). Garim Camera's
filter starts the host from that value and from nowhere else (ADR-0021,
amendment "the filter starts the host").
[Changed 2026-12-21: superseded by ADR-0021's change of that day: the
installer writes no value and sets no key; the filter starts the host at
`<Program Files>\Garim\garim-app.exe`, and only when its own module sits
in `<Program Files>\Garim\filters`. The directory without a low
integrity label stays as written. (Entered by the coordinator; wording
to be reviewed by the maintainer.)] [Changed
2026-12-09 (#619): the shipped filter does not call the start step: a
reader's run only records that it wants the host. The call returns with
the change that completes the conditions of this note; from then on both
that call and the value are needed for a start. (Entered by the
coordinator; wording to be reviewed by the maintainer.)]
[2026-12-21: with no value, that call is the switch. (Entered by the
coordinator; wording to be reviewed by the maintainer.)]
[Changed 2026-12-21: read "the call of the start step is added to the
filter only once ALL of these hold": with the host found beside the
module every installation would start it from the moment the call
exists, so the list that held back the value now holds back the call
("an installer" in the reason given in 2026-12-02's parenthesis reads
"the filter"). One more condition joins the list: a test starts the host
through the filter's product step from the installed place (no test runs
that since the value went). The test that keeps the call out of the
filter and the check of the built filters' imports name this list.
(Entered by the coordinator; wording to be reviewed by the maintainer.)]
Order of work: the installer
writes the value only once ALL of these hold (amended on 2026-12-02: the
first alone would let an installer start a host that never quits and that
nothing on screen accounts for): the app accepts the argument the filter
passes (`--started-by-camera`) and ends silently when another instance
runs; a host started that way quits by itself when no reader is known
(ADR-0012 rule 2: 30 s); something on screen accounts for a running host
(a tray); a start by hand while such a host runs is answered; and on
Windows a reader's count may start the loop; and the maintainer has
decided what a host with no window and no tray does under "show as is",
and that is built (a tray that could not be made is not covered by "a
tray accounts for a running host"). The app accepts the argument since
2026-12-02: a host started by the filter takes the one-instance lock and,
until a host without a window is built, ends at once with one log line
and nothing shown. [2026-12-28: on Windows that is still so; on macOS a host with its window hidden is built (#1019; ADR-0012's amendment of 2026-12-27, "As built").]
The value names a file on a fixed local disk by drive letter; the filter
refuses anything else.
[2026-12-21: read "the host's path" for "the value"; ADR-0021. (Entered
by the coordinator; wording to be reviewed by the maintainer.)] The names are provisional until
the installer's design, which may instead have the filter find the host
beside its own module.
[2026-12-21: decided so, in the form ADR-0021 gives: the host under
Program Files, the filter's module in `Garim\filters` there. (Entered by
the coordinator; wording to be reviewed by the maintainer.)]

## Amendment, 2026-12-16: the camera extension carries a version of its own

Entered by the coordinator as this ADR's owner; self-approved under the
maintainer's delegation of 2026-12-02 where it is the coordinator's own,
and on the maintainer's word where one is quoted; wording to be reviewed
by the maintainer.

The maintainer's word: "응" (2026-12-16), to the proposal that the camera
extension gets a version of its own, raised only when its contents
change, the measurement first (ADR-0012's amendment of this day holds
the measurement).

**The decision.** The camera extension carries a version of its own,
kept in `platform/macos/CameraExtension/VERSION`, not the app's; its
first value is `1.0.0`, which differs from every copy installed before
it. In a release bundle both of the extension's version strings are that
version; the host's are the workspace version. A development build's
extension takes the build number as its CFBundleVersion and the
extension's version as its short string, so every development build is
replaced by the next. The extension's version is raised when anything
built into the extension changes and may be raised at any time; it is
never lowered or reused.
[On 2026-12-21 the version was raised once, 1.0.0 to 1.0.1, with
nothing built into the extension changed, on the maintainer's word, so
that the update rehearsal before 0.1.0 replaces an installed extension
(#884).]

**Why.** When the version strings of the bundle's extension differ from
the installed copy's, the system asks Garim and Garim answers "replace"
(ADR-0012). From v0.0.1 to v0.0.4 they differed at every release,
although the extension's sources did not change (one comment in its
build file aside). Each replacement ends the running extension's process
(a reader across a replacement, measured on the development Mac on
2026-12-11 and recorded in ADR-0029: grey within 0.19 s, disconnected 14 ms after the request
completed), makes Garim restart itself once, and exposes the user to a
fault of macOS in which a replaced camera extension is not started
(ADR-0012's amendment of this day).

**What holds it.** A test fails when anything built into the extension
changes without the version raised: a digest, recorded in the same file,
over the sources the build compiles into the extension, its Info.plist
template, its entitlements, the text written into it and the scripts
that write it, the marked part of the build file and the deployment
target's value; the test compares with the base commit, so that the
digest cannot simply be refreshed, and the release script checks the
digest again before any build. STATED LIMIT: the digest does not see the
toolchain, the signing or the system's frameworks, so a change that
comes only from rebuilding (a newer compiler, a renewed signature)
never reaches a Mac that keeps its installed copy, unless the version
is raised for it by hand.
[Added 2026-12-17.] The digest does not see the provisioning profile
embedded at signing either, and a kept copy keeps its profile: so the
file records, beside the version and the digest, the day on which that
profile ends (`profile-expires`), the release script's building forms
refuse a release whose recorded day is less than five years away, and
the signing forms refuse a profile that ends before the recorded day
(`docs/release.md`, "Before a tag"). Limits of that: the day is held to
its shape only; an earlier day than the profile's real end is accepted;
what a Mac does with an installed extension whose profile has ended was
not measured.

**A newer host with an older extension.** This is new: until now the
two always came from one build. What the two must agree on is pinned by
seven tests that read the host's Rust against the extension's Swift: the
device's identifier; the reader-count property with its scope and
element; the frame's size and pixel format; the pixel buffers'
attributes; the sink's direction; the clock of the presentation time;
the cadence against the extension's placeholder time-out. A change to
any of them is a change of the extension and raises its version. A
protocol number exchanged between host and extension was considered and
not taken: the extension's half of every item lives in its sources and
the seven tests tie the host's half to it, so the extension's version,
guarded by those tests, says what a protocol number would.

**The profile an installed copy carries.** An installed copy now
outlives the release that brought it, with the provisioning profile it
was signed with. The file records the expiry of the profile the current
version was released with. Two checks: a release is refused when that
date is nearer than five years (then the version is raised with a newer
profile); and the signing step refuses when the recorded date is later
than the expiry of the profile it is signing with (after a renewal the
recorded date is the older profile's until the version is raised). The
five years are Garim's own number: none of the sources named in this
amendment states a margin, and no search beyond them was made.
A renewed certificate by itself raises nothing. Basis, and its limit:
Apple's Developer ID page says, for apps, that an app signed while the
certificate was valid keeps running after the certificate expires, and
that an app whose Developer ID provisioning profile expires no longer
launches; that the same holds for a system extension is inferred, not
stated.

**Considered, with the precedent.**

- *The extension's version follows the app's (as until now).* OBS's
  code always answers "replace" and compares no versions; its issue
  10381 is the fault this amendment makes rare. Not taken.
- *The extension has its own version (taken).* VTubeLeaf
  (`moonrailgun/vtubeleaf`, commit 2e42e872, "fix(camera): preserve
  extension versions and guide recovery") pins the extension's
  Info.plist at its own version, no longer copies the app's ("app-only
  releases must not replace a working CMIO service") and has a test for
  it. The idea is taken; no code.
- *The host deactivates and activates the extension by itself when it is
  not started.* Not possible without an authorisation prompt (ADR-0012's
  amendment of this day).
- *A button with which the user reinstalls the extension.* VCam has one
  ("Reinstall"); it treats the fault after it happened and needs the
  same prompt. Not taken for 0.1.0; the last set-up screen's steps and
  the help page cover the cure.

**Owed as rehearsal rows before 0.1.0.** The first release of this form
over an installed 0.0.x (one replacement, to `1.0.0`); an update that
leaves the extension's version alone, with a restart of the Mac after
it; an update that raises it; a second Mac; a Mac or a guest with System
Integrity Protection fully on; whether Apple's notary service remarks on
a bundle whose extension's version differs from the app's (not known;
the first rehearsal of this form shows it). On the row with System
Integrity Protection fully on: both Macs measured so far have the same
custom state, no macOS guest exists in this project, and the maintainer,
asked on 2026-12-16, offered no such Mac; the row stays owed, and a
release without it would depart from the design and say so as a limit,
which is the maintainer's to accept at that release. Stated as limits,
not rows: macOS 12.3 to 15 (no such machine is used here).

