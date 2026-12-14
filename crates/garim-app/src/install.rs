// SPDX-License-Identifier: GPL-3.0-or-later
//! Where the host finds its ONNX Runtime library, the YuNet model, the
//! face-landmark model and the background model: at one fixed place per
//! file inside its own installation, resolved from the executable's
//! canonical path, and nowhere else (ADR-0019). Nothing here
//! reads an environment variable or searches a list of directories, so the
//! absolute path the loader needs (ADR-0007) has one source.
//!
//! [`Layout::current`] holds the module's only `cfg(target_os)`; every
//! layout is a value, so each one is tested on every system.

use std::path::{Path, PathBuf};

use garim_core::{Recovery, Stage, StageError};
use garim_vision::{DetectionRule, SegmenterKind};

use crate::pipeline::{
    DetectorSource, LandmarkSource, MulticlassSource, SegmenterSource, segmenter_file_ok,
};

/// The bundled YuNet model's file name (`models/MANIFEST.toml`).
pub const YUNET_FILE: &str = "face_detection_yunet_2023mar.onnx";

/// The bundled YuNet model's SHA-256, as `models/MANIFEST.toml` records it.
/// The factory refuses a model file whose digest differs (ADR-0019); a test
/// checks this value against the manifest and the file.
pub const YUNET_SHA256: [u8; 32] = [
    0x8f, 0x23, 0x83, 0xe4, 0xdd, 0x3c, 0xfb, 0xb4, 0x55, 0x3e, 0xa8, 0x71, 0x81, 0x07, 0xfc, 0x04,
    0x23, 0x21, 0x0d, 0xc9, 0x64, 0xf9, 0xf4, 0x28, 0x06, 0x04, 0x80, 0x4e, 0xd2, 0x55, 0x2f, 0xa4,
];

/// The bundled face-landmark model's file name (`models/MANIFEST.toml`).
pub const LANDMARKS_FILE: &str = "face_landmarks_detector.onnx";

/// The bundled face-landmark model's SHA-256, as `models/MANIFEST.toml`
/// records it. The landmark factory refuses a model file whose digest
/// differs (ADR-0019, amendment of 2026-12-05); a test checks this value
/// against the manifest and the file.
pub const LANDMARKS_SHA256: [u8; 32] = [
    0x03, 0x25, 0x07, 0x7d, 0xa1, 0x25, 0xfc, 0x52, 0x0c, 0xe0, 0x26, 0xc4, 0x17, 0x69, 0x07, 0x0e,
    0xf9, 0x9b, 0x79, 0xa2, 0x61, 0xd5, 0x38, 0xa3, 0x4b, 0x4a, 0x6a, 0xb0, 0xe2, 0x5e, 0x91, 0xb2,
];

/// The bundled background model's file name (`models/MANIFEST.toml`,
/// ADR-0028). It lies at `models/selfie_segmenter_landscape/` beside the
/// face models (ADR-0019, amendment of 2026-12-11).
pub const SEGMENTER_FILE: &str = "selfie_segmenter_landscape.onnx";

/// The bundled background model's SHA-256, as `models/MANIFEST.toml`
/// records it; a test checks this value against the manifest and the file.
/// Unlike the face models' files, this one is not required: [`Paths`]
/// names it, and a start only checks it ([`has_segmenter`]); it is loaded
/// when the background effect first runs, and by the self-check. A missing
/// or refused file only keeps the background effect from running
/// (ADR-0028, item 5).
pub const SEGMENTER_SHA256: [u8; 32] = [
    0x9c, 0x97, 0xcb, 0xbb, 0xd7, 0x1b, 0x22, 0x25, 0x4e, 0x78, 0x19, 0xa1, 0x40, 0x79, 0x05, 0xb6,
    0x76, 0x8a, 0x3a, 0x32, 0x8a, 0xb2, 0x93, 0xd0, 0x72, 0xf0, 0x5a, 0x2f, 0x73, 0xd7, 0x6f, 0xde,
];

/// The bundled multiclass segmentation model's file name
/// (`models/MANIFEST.toml`, ADR-0028's amendment of 2026-12-14). It lies at
/// `models/selfie_multiclass/` (ADR-0019, amendment of 2026-12-14), and
/// only the macOS layout offers it ([`locate`]): Windows' and Linux'
/// packages may carry it, unread.
pub const MULTICLASS_FILE: &str = "selfie_multiclass_256x256.onnx";

/// The bundled multiclass model's SHA-256, as `models/MANIFEST.toml`
/// records it; a test checks this value against the manifest and the file.
/// Checked when the model is built, not when the run's choice starts
/// ([`segmenter_start`] looks only for the file).
pub const MULTICLASS_SHA256: [u8; 32] = [
    0xba, 0x51, 0x08, 0x2d, 0x36, 0x68, 0x9b, 0x9e, 0x2a, 0x27, 0xee, 0x46, 0x85, 0x16, 0x1f, 0x03,
    0xd0, 0x3c, 0x66, 0x4c, 0xa6, 0x08, 0xf0, 0xce, 0x33, 0x66, 0x9a, 0x8b, 0xab, 0x3b, 0x53, 0xfa,
];

/// Which system's installation layout to resolve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    /// `Garim.app/Contents/MacOS/<exe>`: the library in
    /// `Contents/Frameworks`, the model in `Contents/Resources`. Only the
    /// `Contents/MacOS` part is checked, not the bundle's own name: a
    /// renamed bundle is still the user's installation, and a directory
    /// that merely looks like one gains nothing, since the library must
    /// exist there and the model must match [`YUNET_SHA256`].
    MacBundle,
    /// Both files under the executable's directory.
    Windows,
    /// `<prefix>/bin/<exe>`: the library in `<prefix>/lib/garim`, the model
    /// in `<prefix>/share/garim`.
    Linux,
}

impl Layout {
    /// The layout of the system this build runs on; `None` on a system
    /// ADR-0019 gives no layout.
    pub(crate) const fn current() -> Option<Layout> {
        if cfg!(target_os = "macos") {
            Some(Layout::MacBundle)
        } else if cfg!(target_os = "windows") {
            Some(Layout::Windows)
        } else if cfg!(target_os = "linux") {
            Some(Layout::Linux)
        } else {
            None
        }
    }
}

/// The four files of ADR-0019 and its amendments. Absolute when the
/// executable path they were resolved from is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Paths {
    /// The ONNX Runtime library, for `garim_vision::runtime::onnx_runtime`.
    pub runtime_library: PathBuf,
    /// The YuNet model file, checked against [`YUNET_SHA256`] before use.
    pub model: PathBuf,
    /// The face-landmark model file, checked against [`LANDMARKS_SHA256`]
    /// before use. Always set for an installation; absent only for a
    /// development start that did not pass `--landmark-model`.
    pub landmark_model: Option<PathBuf>,
    /// The person-segmentation model file, checked against
    /// [`SEGMENTER_SHA256`] before use. Named for every installation,
    /// whether or not the file is there. A start reads and hashes it once,
    /// off the frame path, only to tell the window whether 흐림 and 이미지
    /// can be offered ([`has_segmenter`]); a missing or changed file is not
    /// an error of the start (ADR-0028 item 5). Absent only for a
    /// development start that did not pass `--segmenter-model`.
    pub segmenter_model: Option<PathBuf>,
    /// The multiclass segmentation model file, checked against
    /// [`MULTICLASS_SHA256`] when it is built. Named by the macOS layout
    /// only, whether or not the file is there; `None` for every other
    /// layout and for a development start (there is no flag for it).
    pub multiclass_model: Option<PathBuf>,
}

/// The four files for an executable at `exe` under `layout`. Pure: no file
/// is read, and the result is built from `exe`'s ancestors (never a `..`
/// component), so it is as normal as `exe`.
///
/// `None` when `exe` has no parent directory, for [`Layout::Linux`] when
/// that directory has no parent either, and for [`Layout::MacBundle`] when
/// the executable's directory is not named `MacOS` or its parent is not
/// named `Contents` (a bare binary run from a build directory is not a
/// bundle).
pub(crate) fn locate(exe: &Path, layout: Layout) -> Option<Paths> {
    let dir = exe.parent().filter(|dir| !dir.as_os_str().is_empty())?;
    let (library, data) = match layout {
        Layout::MacBundle => {
            let contents = dir.parent()?;
            if dir.file_name()? != "MacOS" || contents.file_name()? != "Contents" {
                return None;
            }
            (
                contents.join("Frameworks").join("libonnxruntime.dylib"),
                contents.join("Resources"),
            )
        }
        Layout::Windows => (dir.join("onnxruntime.dll"), dir.to_path_buf()),
        Layout::Linux => {
            let prefix = dir.parent().filter(|p| !p.as_os_str().is_empty())?;
            (
                prefix.join("lib").join("garim").join("libonnxruntime.so"),
                prefix.join("share").join("garim"),
            )
        }
    };
    let models = data.join("models");
    let multiclass_model = match layout {
        Layout::MacBundle => Some(models.join("selfie_multiclass").join(MULTICLASS_FILE)),
        Layout::Windows | Layout::Linux => None,
    };
    Some(Paths {
        multiclass_model,
        runtime_library: library,
        model: models.join("yunet").join(YUNET_FILE),
        landmark_model: Some(models.join("face_landmarks_detector").join(LANDMARKS_FILE)),
        segmenter_model: Some(
            models
                .join("selfie_segmenter_landscape")
                .join(SEGMENTER_FILE),
        ),
    })
}

/// The four files of this installation: `std::env::current_exe()`,
/// canonicalised (a symlinked launcher resolves to the real installation;
/// on Windows the result is a verbatim `\\?\` path, which `std::fs` and the
/// library loader accept), then [`locate`] under [`Layout::current`].
///
/// # Errors
///
/// `StageError { stage: Detect, recovery: Fatal }` when the executable's
/// path cannot be read or canonicalised (the `io::ErrorKind` is logged),
/// when the system has no layout, or when the executable is not inside one.
/// The logged events carry no path.
pub fn installed() -> Result<Paths, StageError> {
    installed_from(std::env::current_exe(), Layout::current())
}

/// The detector to build from `paths`: the bundled model's digest and the
/// default detection rule. The self-check and the window's loop both build
/// from this, so the self-check tests the detector the window runs.
pub(crate) fn detector_source(paths: Paths) -> DetectorSource {
    DetectorSource {
        runtime_library: paths.runtime_library,
        model: paths.model,
        model_sha256: YUNET_SHA256,
        rule: DetectionRule::default(),
    }
}

/// The landmark model to build from `paths`, with the bundled model's
/// digest; `None` when `paths` names no landmark model (a development
/// start without `--landmark-model`).
pub(crate) fn landmark_source(paths: &Paths) -> Option<LandmarkSource> {
    let model = paths.landmark_model.clone()?;
    Some(LandmarkSource {
        runtime_library: paths.runtime_library.clone(),
        model,
        model_sha256: LANDMARKS_SHA256,
    })
}

/// The background model to build from `paths`, with the bundled model's
/// digest; `None` when `paths` names no background model (a development
/// start without `--segmenter-model`).
pub(crate) fn segmenter_source(paths: &Paths) -> Option<SegmenterSource> {
    let model = paths.segmenter_model.clone()?;
    Some(SegmenterSource {
        runtime_library: paths.runtime_library.clone(),
        model,
        model_sha256: SEGMENTER_SHA256,
    })
}

/// The multiclass model to build from `paths`, with the bundled model's
/// digest; `None` where the layout does not offer it.
pub(crate) fn multiclass_source(paths: &Paths) -> Option<MulticlassSource> {
    Some(MulticlassSource {
        model: paths.multiclass_model.clone()?,
        model_sha256: MULTICLASS_SHA256,
    })
}

/// Where the run's choice of background model starts: `Multiclass` when
/// the layout offers the multiclass file and a file is there, else
/// `Landscape`. One look at the file's metadata, no read and no hash (the
/// bytes are checked when the model is built, and a wrong file then falls
/// back to the landscape model); a layout that does not offer the file is
/// answered without touching the disk. A look that fails is `Landscape`,
/// never an error.
pub(crate) fn segmenter_start(paths: &Paths) -> SegmenterKind {
    match &paths.multiclass_model {
        Some(path) if path.is_file() => SegmenterKind::Multiclass,
        _ => SegmenterKind::Landscape,
    }
}

/// Whether the background model at `paths` (given, or else this
/// installation's, as the real source resolves them) is the bundled one, so
/// the window may offer 흐림 and 이미지. Reads and hashes the file once,
/// off the frame path; loads no ONNX Runtime. `false` when no paths were
/// given and the executable resolves to no installation (only under the
/// macOS layout, outside a bundle: under the Windows and Linux layouts
/// every executable resolves to paths, and the file decides), when no
/// background model is named, or when the file is missing or has another
/// digest; none of these is an error of the start.
pub fn has_segmenter(paths: Option<&Paths>) -> bool {
    match paths.cloned().map_or_else(installed, Ok) {
        Ok(paths) => segmenter_source(&paths).is_some_and(|source| segmenter_file_ok(&source)),
        Err(_) => false,
    }
}

/// [`installed`] for a given executable path and layout, so the
/// canonicalisation and both failures can be tested.
fn installed_from(
    exe: std::io::Result<PathBuf>,
    layout: Option<Layout>,
) -> Result<Paths, StageError> {
    let exe = exe.and_then(std::fs::canonicalize).map_err(|error| {
        tracing::error!(kind = ?error.kind(), "the executable's path could not be resolved");
        DETECT_FATAL
    })?;
    layout
        .and_then(|layout| locate(&exe, layout))
        .ok_or_else(|| {
            tracing::error!("the executable is not inside an installation of this system's layout");
            DETECT_FATAL
        })
}

pub(crate) const DETECT_FATAL: StageError = StageError {
    stage: Stage::Detect,
    recovery: Recovery::Fatal,
};

#[cfg(test)]
mod tests {
    use std::path::Component;

    use proptest::prelude::*;
    use sha2::{Digest, Sha256};

    use super::*;

    fn located(exe: &str, layout: Layout) -> Option<(PathBuf, PathBuf)> {
        locate(Path::new(exe), layout).map(|paths| (paths.runtime_library, paths.model))
    }

    #[test]
    fn a_mac_bundle_resolves_to_frameworks_and_resources() {
        assert_eq!(
            located(
                "/Applications/Garim.app/Contents/MacOS/Garim",
                Layout::MacBundle
            ),
            Some((
                PathBuf::from("/Applications/Garim.app/Contents/Frameworks/libonnxruntime.dylib"),
                PathBuf::from(
                    "/Applications/Garim.app/Contents/Resources/models/yunet/\
                     face_detection_yunet_2023mar.onnx"
                ),
            ))
        );
    }

    #[test]
    fn a_windows_directory_resolves_beside_the_executable() {
        assert_eq!(
            located("/Program Files/Garim/garim.exe", Layout::Windows),
            Some((
                PathBuf::from("/Program Files/Garim/onnxruntime.dll"),
                PathBuf::from(
                    "/Program Files/Garim/models/yunet/face_detection_yunet_2023mar.onnx"
                ),
            ))
        );
    }

    #[test]
    fn a_linux_prefix_resolves_to_lib_and_share() {
        assert_eq!(
            located("/usr/bin/garim", Layout::Linux),
            Some((
                PathBuf::from("/usr/lib/garim/libonnxruntime.so"),
                PathBuf::from("/usr/share/garim/models/yunet/face_detection_yunet_2023mar.onnx"),
            ))
        );
    }

    #[test]
    fn a_bare_binary_on_macos_is_not_a_bundle() {
        for exe in [
            "/Users/dev/garim/target/debug/garim",
            "/Applications/Garim.app/Contents/Other/Garim",
            "/Applications/Garim.app/Stuff/MacOS/Garim",
            "/MacOS/Garim",
        ] {
            assert_eq!(located(exe, Layout::MacBundle), None, "{exe}");
        }
    }

    #[test]
    fn a_path_without_a_parent_is_refused() {
        for layout in [Layout::MacBundle, Layout::Windows, Layout::Linux] {
            for exe in ["/", "", "garim"] {
                assert_eq!(located(exe, layout), None, "{exe} {layout:?}");
            }
        }
        assert_eq!(located("/garim", Layout::Linux), None);
    }

    /// An installation tree under a unique temp directory (for the symlink
    /// test, with a launcher symlinked to it elsewhere); removed on drop.
    struct LinkedInstallation(PathBuf);

    impl Drop for LinkedInstallation {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_launcher_resolves_to_the_real_installation() {
        let root = std::env::temp_dir().join(format!("garim-install-{}", std::process::id()));
        let tree = LinkedInstallation(root.clone());
        let macos = root.join("real/Garim.app/Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::write(macos.join("Garim"), b"").unwrap();
        let launcher = root.join("bin/garim");
        std::os::unix::fs::symlink(macos.join("Garim"), &launcher).unwrap();
        let paths = installed_from(Ok(launcher), Some(Layout::MacBundle)).unwrap();
        let contents = std::fs::canonicalize(root.join("real/Garim.app/Contents")).unwrap();
        assert!(
            paths.model.starts_with(&contents),
            "{}",
            paths.model.display()
        );
        drop(tree);
    }

    #[test]
    fn an_executable_that_cannot_be_resolved_is_fatal() {
        let missing = std::env::temp_dir().join("garim-no-such-dir/Contents/MacOS/Garim");
        let error = std::io::Error::from(std::io::ErrorKind::NotFound);
        for exe in [Err(error), Ok(missing)] {
            let result = installed_from(exe, Layout::current());
            assert_eq!(result, Err(DETECT_FATAL));
        }
    }

    #[test]
    fn an_unknown_system_is_fatal() {
        let exe = std::env::current_exe();
        assert_eq!(installed_from(exe, None), Err(DETECT_FATAL));
    }

    #[test]
    fn current_layout_is_this_systems() {
        let expected = match std::env::consts::OS {
            "macos" => Some(Layout::MacBundle),
            "windows" => Some(Layout::Windows),
            "linux" => Some(Layout::Linux),
            _ => None,
        };
        assert_eq!(Layout::current(), expected);
    }

    fn repository_file(path: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(path)
    }

    /// The `sha256` of the manifest's entry `name`, by a line scan: the
    /// first `sha256` line after `name = "<name>"` and before the next
    /// `[[model]]`, so an entry without a digest fails here instead of
    /// taking the next model's. `lines()` ends lines at "\n" or "\r\n", so
    /// a Windows checkout with CRLF endings reads the same.
    fn manifest_digest(name: &str) -> [u8; 32] {
        let manifest = std::fs::read_to_string(repository_file("models/MANIFEST.toml")).unwrap();
        let quoted = format!("\"{name}\"");
        let hex = manifest
            .lines()
            .skip_while(|line| line.split('=').map(str::trim).ne(["name", quoted.as_str()]))
            .skip(1)
            .take_while(|line| line.trim() != "[[model]]")
            .find_map(|line| line.trim().strip_prefix("sha256"))
            .and_then(|rest| rest.split('"').nth(1))
            .unwrap();
        let mut digest = [0_u8; 32];
        for (byte, pair) in digest.iter_mut().zip(hex.as_bytes().chunks(2)) {
            *byte = u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap();
        }
        assert_eq!(hex.len(), 64, "{hex}");
        digest
    }

    #[test]
    fn the_compiled_hash_equals_the_manifests_and_the_files() {
        assert_eq!(manifest_digest("yunet"), YUNET_SHA256, "the manifest");
        let file = std::fs::read(repository_file("models/yunet").join(YUNET_FILE)).unwrap();
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(&file)),
            YUNET_SHA256,
            "the file"
        );
    }

    #[test]
    fn the_compiled_landmark_hash_equals_the_manifests_and_the_files() {
        assert_eq!(
            manifest_digest("face_landmarks_detector"),
            LANDMARKS_SHA256,
            "the manifest"
        );
        let file =
            std::fs::read(repository_file("models/face_landmarks_detector").join(LANDMARKS_FILE))
                .unwrap();
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(&file)),
            LANDMARKS_SHA256,
            "the file"
        );
    }

    #[test]
    fn the_compiled_segmenter_hash_equals_the_manifests_and_the_files() {
        assert_eq!(
            manifest_digest("selfie_segmenter_landscape"),
            SEGMENTER_SHA256,
            "the manifest"
        );
        let file = std::fs::read(
            repository_file("models/selfie_segmenter_landscape").join(SEGMENTER_FILE),
        )
        .unwrap();
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(&file)),
            SEGMENTER_SHA256,
            "the file"
        );
    }

    /// A missing background model only refuses the background effect
    /// (ADR-0028, item 5): an installation that holds the face models and
    /// not the segmenter still resolves, and it names the segmenter's place
    /// without that file being there, so resolving neither opens nor
    /// requires it.
    #[test]
    fn an_installation_without_the_background_model_resolves() {
        let root = std::env::temp_dir().join(format!("garim-no-segmenter-{}", std::process::id()));
        let tree = LinkedInstallation(root.clone());
        let resources = root.join("Garim.app/Contents/Resources/models");
        let macos = root.join("Garim.app/Contents/MacOS");
        std::fs::create_dir_all(resources.join("yunet")).unwrap();
        std::fs::create_dir_all(resources.join("face_landmarks_detector")).unwrap();
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::write(macos.join("Garim"), b"").unwrap();
        let paths = installed_from(Ok(macos.join("Garim")), Some(Layout::MacBundle)).unwrap();
        assert!(!resources.join("selfie_segmenter_landscape").exists());
        assert!(landmark_source(&paths).is_some());
        // Every field named and no `..`: a field added to `Paths` later is a
        // compile error here, so whoever adds it must check it against
        // ADR-0028 item 5 (the background model is never required at start).
        let Paths {
            runtime_library,
            model,
            landmark_model,
            segmenter_model,
            multiclass_model,
        } = paths;
        let names = [
            Some(runtime_library),
            Some(model),
            landmark_model,
            multiclass_model,
        ];
        for path in names.iter().flatten() {
            assert!(!path.ends_with(SEGMENTER_FILE), "{}", path.display());
        }
        let Some(segmenter) = segmenter_model else {
            panic!("an installation names the background model");
        };
        assert!(
            segmenter.ends_with(SEGMENTER_FILE),
            "{}",
            segmenter.display()
        );
        assert!(!segmenter.exists(), "{}", segmenter.display());
        drop(tree);
    }

    #[test]
    fn locate_names_the_segmenter_under_every_layout() {
        let cases = [
            (
                "/Applications/Garim.app/Contents/MacOS/Garim",
                Layout::MacBundle,
                "/Applications/Garim.app/Contents/Resources/models/selfie_segmenter_landscape/\
                 selfie_segmenter_landscape.onnx",
            ),
            (
                "/Program Files/Garim/garim.exe",
                Layout::Windows,
                "/Program Files/Garim/models/selfie_segmenter_landscape/\
                 selfie_segmenter_landscape.onnx",
            ),
            (
                "/usr/bin/garim",
                Layout::Linux,
                "/usr/share/garim/models/selfie_segmenter_landscape/\
                 selfie_segmenter_landscape.onnx",
            ),
        ];
        for (exe, layout, expected) in cases {
            let located = locate(Path::new(exe), layout).and_then(|paths| paths.segmenter_model);
            assert_eq!(located, Some(PathBuf::from(expected)), "{exe}");
        }
    }

    #[test]
    fn the_installed_segmenter_source_uses_the_compiled_digest() {
        let paths = locate(Path::new("/usr/bin/garim"), Layout::Linux).unwrap();
        let source = segmenter_source(&paths).unwrap();
        assert_eq!(source.model_sha256, SEGMENTER_SHA256);
        assert_eq!(Some(source.model), paths.segmenter_model);
        assert_eq!(source.runtime_library, paths.runtime_library);
    }

    #[test]
    fn a_development_start_without_the_flag_has_no_segmenter_source() {
        let paths = Paths {
            runtime_library: PathBuf::from("/lib/ort"),
            model: PathBuf::from("m.onnx"),
            landmark_model: Some(PathBuf::from("l.onnx")),
            segmenter_model: None,
            multiclass_model: None,
        };
        assert!(segmenter_source(&paths).is_none());
    }

    /// Without given paths a test executable has no background model to
    /// offer, on every system: under the macOS layout it is in no bundle,
    /// so no installation resolves; under the Windows and Linux layouts the
    /// installation's paths resolve beside or above the executable and name
    /// a model file that is not there.
    #[test]
    fn a_test_executable_has_no_background_model_to_offer() {
        assert!(!has_segmenter(None));
    }

    /// Each layout, chosen by `locate`'s argument and not by the host,
    /// names a background model under an installation that does not exist,
    /// and that named but missing file is not offered.
    #[test]
    fn a_located_installation_without_the_model_file_has_none() {
        let root = std::env::temp_dir().join("garim-no-such-installation");
        let cases = [
            (
                root.join("Garim.app/Contents/MacOS/Garim"),
                Layout::MacBundle,
            ),
            (root.join("Garim/garim.exe"), Layout::Windows),
            (root.join("bin/garim"), Layout::Linux),
        ];
        for (exe, layout) in cases {
            let paths = locate(&exe, layout).unwrap();
            assert!(paths.segmenter_model.is_some(), "{layout:?}");
            assert!(!has_segmenter(Some(&paths)), "{layout:?}");
        }
    }

    #[test]
    fn has_segmenter_follows_the_named_file() {
        let paths = |segmenter_model| Paths {
            runtime_library: PathBuf::from("/no-such-dir/libonnxruntime.dylib"),
            model: PathBuf::from("m.onnx"),
            landmark_model: None,
            segmenter_model,
            multiclass_model: None,
        };
        let bundled = repository_file("models/selfie_segmenter_landscape").join(SEGMENTER_FILE);
        assert!(
            has_segmenter(Some(&paths(Some(bundled)))),
            "the bundled model"
        );
        let missing = std::env::temp_dir()
            .join("garim-no-such-dir")
            .join(SEGMENTER_FILE);
        assert!(
            !has_segmenter(Some(&paths(Some(missing)))),
            "a missing file"
        );
        assert!(!has_segmenter(Some(&paths(None))), "no model named");
    }

    #[test]
    fn the_compiled_multiclass_hash_equals_the_manifests_and_the_files() {
        assert_eq!(
            manifest_digest("selfie_multiclass"),
            MULTICLASS_SHA256,
            "the manifest"
        );
        let file = std::fs::read(repository_file("models/selfie_multiclass").join(MULTICLASS_FILE))
            .unwrap();
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(&file)),
            MULTICLASS_SHA256,
            "the file"
        );
    }

    #[test]
    fn a_mac_bundle_resolves_the_multiclass_model() {
        let paths = locate(
            Path::new("/Applications/Garim.app/Contents/MacOS/Garim"),
            Layout::MacBundle,
        )
        .unwrap();
        assert_eq!(
            paths.multiclass_model,
            Some(PathBuf::from(
                "/Applications/Garim.app/Contents/Resources/models/selfie_multiclass/\
                 selfie_multiclass_256x256.onnx"
            ))
        );
        let source = multiclass_source(&paths).unwrap();
        assert_eq!(Some(source.model), paths.multiclass_model);
        assert_eq!(source.model_sha256, MULTICLASS_SHA256);
    }

    /// An installation tree under the temp directory for `layout`, with
    /// the multiclass file written where the macOS layout keeps it relative
    /// to the data directory; removed on drop. Returns the tree and its
    /// executable's path.
    fn tree_with_multiclass(name: &str, layout: Layout) -> (LinkedInstallation, PathBuf) {
        let root = std::env::temp_dir().join(format!("garim-mc-{name}-{}", std::process::id()));
        let tree = LinkedInstallation(root.clone());
        let (exe, data) = match layout {
            Layout::MacBundle => (
                root.join("Garim.app/Contents/MacOS/Garim"),
                root.join("Garim.app/Contents/Resources"),
            ),
            Layout::Windows => (root.join("Garim/garim.exe"), root.join("Garim")),
            Layout::Linux => (root.join("bin/garim"), root.join("share/garim")),
        };
        let place = data.join("models/selfie_multiclass");
        std::fs::create_dir_all(&place).unwrap();
        std::fs::write(place.join(MULTICLASS_FILE), b"not checked here").unwrap();
        (tree, exe)
    }

    /// Windows and Linux carry the file in their packages but never offer
    /// it: each layout is chosen by `locate`'s argument, not by the host,
    /// and with the file present the choice still starts at landscape.
    #[test]
    fn only_the_macos_layout_offers_the_multiclass_file() {
        for layout in [Layout::Windows, Layout::Linux] {
            let (_tree, exe) = tree_with_multiclass(&format!("{layout:?}"), layout);
            let paths = locate(&exe, layout).unwrap();
            assert_eq!(paths.multiclass_model, None, "{layout:?}");
            assert!(multiclass_source(&paths).is_none(), "{layout:?}");
            assert_eq!(
                segmenter_start(&paths),
                SegmenterKind::Landscape,
                "{layout:?}"
            );
        }
        let (_tree, exe) = tree_with_multiclass("mac", Layout::MacBundle);
        let paths = locate(&exe, Layout::MacBundle).unwrap();
        assert_eq!(segmenter_start(&paths), SegmenterKind::Multiclass);
    }

    /// The start rests on the file's presence: its bytes are checked when
    /// the model is built, where a wrong file is the factory's `Fatal` and
    /// the pipeline's fall-back.
    #[test]
    fn a_present_file_of_other_bytes_starts_at_multiclass() {
        let (_tree, exe) = tree_with_multiclass("other-bytes", Layout::MacBundle);
        let paths = locate(&exe, Layout::MacBundle).unwrap();
        assert_eq!(segmenter_start(&paths), SegmenterKind::Multiclass);
    }

    #[test]
    fn the_choice_starts_at_landscape_without_the_multiclass_file() {
        let root = std::env::temp_dir().join("garim-no-such-installation");
        let exe = root.join("Garim.app/Contents/MacOS/Garim");
        let paths = locate(&exe, Layout::MacBundle).unwrap();
        assert!(paths.multiclass_model.is_some());
        assert_eq!(segmenter_start(&paths), SegmenterKind::Landscape);
        let development = Paths {
            multiclass_model: None,
            ..paths
        };
        assert_eq!(segmenter_start(&development), SegmenterKind::Landscape);
    }

    /// A look that fails (a directory the user cannot search) is the
    /// landscape model, not an error. The closed directory is probed
    /// first: a process that can still read it (a superuser) cannot make
    /// the look fail, and the assertion is skipped with a printed reason.
    /// The permissions are restored before any assertion, so a failure
    /// never leaves a closed directory in the temporary tree.
    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_looked_at_starts_at_landscape() {
        use std::os::unix::fs::PermissionsExt as _;
        let (tree, exe) = tree_with_multiclass("closed", Layout::MacBundle);
        let paths = locate(&exe, Layout::MacBundle).unwrap();
        let closed = tree.0.join("Garim.app/Contents/Resources/models");
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();
        let still_readable = std::fs::read_dir(&closed).is_ok();
        let start = segmenter_start(&paths);
        std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o755)).unwrap();
        if still_readable {
            println!("skipped: this process reads a directory of mode 000 (a superuser)");
            return;
        }
        assert_eq!(start, SegmenterKind::Landscape);
    }

    fn located_landmarks(exe: &str, layout: Layout) -> Option<PathBuf> {
        locate(Path::new(exe), layout).and_then(|paths| paths.landmark_model)
    }

    #[test]
    fn a_mac_bundle_resolves_the_landmark_model() {
        assert_eq!(
            located_landmarks(
                "/Applications/Garim.app/Contents/MacOS/Garim",
                Layout::MacBundle
            ),
            Some(PathBuf::from(
                "/Applications/Garim.app/Contents/Resources/models/face_landmarks_detector/\
                 face_landmarks_detector.onnx"
            ))
        );
    }

    #[test]
    fn a_windows_folder_resolves_the_landmark_model() {
        assert_eq!(
            located_landmarks("/Program Files/Garim/garim.exe", Layout::Windows),
            Some(PathBuf::from(
                "/Program Files/Garim/models/face_landmarks_detector/face_landmarks_detector.onnx"
            ))
        );
    }

    #[test]
    fn a_linux_prefix_resolves_the_landmark_model() {
        assert_eq!(
            located_landmarks("/usr/bin/garim", Layout::Linux),
            Some(PathBuf::from(
                "/usr/share/garim/models/face_landmarks_detector/face_landmarks_detector.onnx"
            ))
        );
    }

    #[test]
    fn the_installed_landmark_source_uses_the_compiled_digest() {
        let paths = locate(Path::new("/usr/bin/garim"), Layout::Linux).unwrap();
        let source = landmark_source(&paths).unwrap();
        assert_eq!(source.model_sha256, LANDMARKS_SHA256);
        assert_eq!(Some(source.model), paths.landmark_model);
        assert_eq!(source.runtime_library, paths.runtime_library);
    }

    #[test]
    fn a_development_start_without_the_flag_has_no_landmark_source() {
        let paths = Paths {
            runtime_library: PathBuf::from("/lib/ort"),
            model: PathBuf::from("m.onnx"),
            landmark_model: None,
            segmenter_model: None,
            multiclass_model: None,
        };
        assert!(landmark_source(&paths).is_none());
    }

    /// `std::fs` reads through the canonical path of the test executable,
    /// which on Windows is a verbatim `\\?\` path: the form [`installed`]
    /// hands on.
    #[test]
    fn a_file_reads_through_the_canonical_executable_path() {
        let exe = std::fs::canonicalize(std::env::current_exe().unwrap()).unwrap();
        assert!(exe.is_absolute(), "{}", exe.display());
        assert!(!std::fs::read(&exe).unwrap().is_empty());
    }

    proptest! {
        #[test]
        fn located_paths_are_absolute_normal_and_end_in_the_fixed_names(
            segments in proptest::collection::vec("[A-Za-z0-9_ -][A-Za-z0-9._ -]{0,10}", 0..5),
            name in "[A-Za-z0-9_-][A-Za-z0-9._-]{0,10}",
        ) {
            let mut base = std::env::temp_dir();
            base.extend(&segments);
            let bundle = base.join("Garim.app").join("Contents").join("MacOS").join(&name);
            let cases = [
                (base.join(&name), Layout::Windows, "onnxruntime.dll"),
                (base.join(&name), Layout::Linux, "libonnxruntime.so"),
                (bundle, Layout::MacBundle, "libonnxruntime.dylib"),
            ];
            for (exe, layout, library) in cases {
                let paths = locate(&exe, layout).unwrap();
                for path in [&paths.runtime_library, &paths.model] {
                    prop_assert!(path.is_absolute(), "{}", path.display());
                    prop_assert!(!path.components().any(|c| c == Component::ParentDir));
                }
                prop_assert!(paths.runtime_library.ends_with(library));
                prop_assert!(paths.model.ends_with(Path::new("models/yunet").join(YUNET_FILE)));
                let Some(landmarks) = paths.landmark_model.as_deref() else {
                    return Err(TestCaseError::fail("no landmark model"));
                };
                let normal = !landmarks.components().any(|c| c == Component::ParentDir);
                let place = Path::new("models/face_landmarks_detector").join(LANDMARKS_FILE);
                prop_assert!(landmarks.is_absolute(), "{}", landmarks.display());
                prop_assert!(normal, "{}", landmarks.display());
                prop_assert!(landmarks.ends_with(&place), "{}", landmarks.display());
                let Some(segmenter) = paths.segmenter_model.as_deref() else {
                    return Err(TestCaseError::fail("no background model"));
                };
                let normal = !segmenter.components().any(|c| c == Component::ParentDir);
                let place = Path::new("models/selfie_segmenter_landscape").join(SEGMENTER_FILE);
                prop_assert!(segmenter.is_absolute(), "{}", segmenter.display());
                prop_assert!(normal, "{}", segmenter.display());
                prop_assert!(segmenter.ends_with(&place), "{}", segmenter.display());
            }
        }
    }
}
