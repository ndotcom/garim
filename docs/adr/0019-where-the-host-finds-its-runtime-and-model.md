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
  Authenticode with the installer) and is not hashed by the host.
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

### Amendment, 2026-12-16: the camera extension carries a version of its own

Entered by the coordinator as this ADR's owner; self-approved under the
maintainer's delegation of 2026-12-02 where it is the coordinator's own,
and on the maintainer's word where one is quoted; wording to be reviewed
by the maintainer.

The maintainer's word: "응" (2026-12-16), to the proposal that the camera
extension gets a version of its own, raised only when its contents
change, the measurement first.

The camera extension carries a version of its own, kept in
`platform/macos/CameraExtension/VERSION`, not the app's. In a release
bundle both of the extension's version strings are that version; the
host's are the workspace version. A development build keeps today's
form: the extension's bundle version is the build number, so every
development build replaces the installed copy. The extension's version
is raised when anything built into the extension changes (a test holds
it, and the release script checks it again before any build) and may be
raised at any time; it is never lowered or reused. The file also records
the expiry of the provisioning profile the current version was released
with, because an installed copy now outlives the release that brought
it: a release is refused when that date is nearer than five years, and
then the version is raised with a newer profile. A renewed certificate
by itself raises nothing (Apple's Developer ID page: software signed
while the certificate was valid keeps running after it expires).

Why: the system replaces an installed camera extension whenever the
version strings differ, and until now they differed at every release
although the extension's sources had not changed since v0.0.1. Each
replacement stops the camera for whoever is using it, makes Garim
restart itself once, and exposes the user to a fault of macOS in which
a replaced camera extension is not started (ADR-0012's amendment of this
day). The licence is not touched.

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
amendment "the filter starts the host"). [Changed
2026-12-09 (#619): the shipped filter does not call the start step: a
reader's run only records that it wants the host. The call returns with
the change that completes the conditions of this note; from then on both
that call and the value are needed for a start. (Entered by the
coordinator; wording to be reviewed by the maintainer.)] Order of work: the installer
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
and nothing shown.
The value names a file on a fixed local disk by drive letter; the filter
refuses anything else. The names are provisional until
the installer's design, which may instead have the filter find the host
beside its own module.
