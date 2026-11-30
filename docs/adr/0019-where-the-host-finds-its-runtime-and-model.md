---
status: "proposed"
date: 2026-12-01
decision-makers: []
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
  file in any build.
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
- Bad, because a development run needs two arguments.
- Bad, because the Linux layout fixes the tarball and package shape
  before phase 5 chooses the formats.
- License consequence: none. A SHA-256 implementation is needed in
  `garim-app`; which crate (for example `sha2`, MIT OR Apache-2.0) is
  named when this ADR is accepted, with `license-auditor`.

Open, for the maintainer or a later check:

- Whether the hash check is worth a dependency, or the platform
  signature is enough for the model too.
- A bare binary started from a terminal has its camera request charged
  to the terminal ("responsible process"); development runs on the Mac
  therefore prompt for the terminal, not for Garim. Accepted for
  development, or a development bundle is built.
- `privacy-invariants.md` asks whether code opens "files outside the
  config dir" and does not mention the installation directory; reading
  these two files from it needs one sentence there.

### Confirmation

- Unit tests of the path resolution for each system's layout, from a
  given executable path (no file access).
- Tests: a model with one byte changed is refused and the output is
  neutral; a release build ignores the development arguments.
- The release check opens the built bundle or archive and asserts both
  files are at their places and nowhere else.

## More Information

Relates to ADR-0003, ADR-0007, ADR-0009, ADR-0018 (proposed). Sources:
Apple, "Placing content in a bundle" and TN2206; Microsoft Learn,
"Dynamic-link library security"; AppImage packaging guide;
obs-backgroundremoval 1.1.13 `cmake/FetchOnnxruntime.cmake` and
`src/ort-utils/ort-session-utils.cpp`; `ort`'s linking guide; Apple,
"Requesting authorization to capture and save media".
