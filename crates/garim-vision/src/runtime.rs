// SPDX-License-Identifier: GPL-3.0-or-later
//! The process's one ONNX Runtime environment, built with telemetry off.
//!
//! This is the only place that may call `ort::init_from` (`clippy.toml`
//! disallows it elsewhere; ADR-0007). The library is loaded from an absolute
//! path only: `ort`'s default loader panics when the library is missing and
//! searches by bare file name. `ort::sys` exposes the raw C API, which
//! `clippy.toml` does not ban; reaching it needs `unsafe`, which the rules
//! confine to FFI and driver glue.
//!
//! Precedent for the caching rules: `ort` 2.0.0-rc.15 allows one environment
//! per process (`src/environment.rs`, `EnvironmentBuilder::build` returns an
//! error once one exists) and does not cache a failed load (`src/lib.rs`,
//! `G_ORT_LIB.get_or_try_init` stores only a library that loaded). This
//! module follows both: it stores the environment only on success and returns
//! the stored one on every later call.
//!
//! `with_telemetry(false)` alone does not keep Microsoft's builds quiet, so
//! the library is loaded only when `ORT_DISABLE_TELEMETRY` and
//! `ORT_RUNNING_UNIT_TESTS` are both `1`; this module reads them and never
//! writes them (ADR-0007, "Telemetry").

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};

/// The ONNX Runtime environment Garim builds sessions from, kept for the
/// life of the process.
#[derive(Debug)]
pub struct OnnxRuntime {
    environment: ort::environment::Environment,
}

impl OnnxRuntime {
    /// The environment to pass to `ort::session::Session::builder`.
    #[must_use]
    pub fn environment(&self) -> &ort::environment::Environment {
        &self.environment
    }
}

/// Environment variables that must each be exactly `1` before ONNX Runtime
/// is loaded (ADR-0007). No other spelling is accepted: a value the guard
/// would have to parse could be parsed differently by the library.
const TELEMETRY_SWITCHES: [&str; 2] = ["ORT_DISABLE_TELEMETRY", "ORT_RUNNING_UNIT_TESTS"];

/// Why ONNX Runtime could not be initialised. There is no inference and the
/// caller keeps the output neutral (ADR-0007); none of these is stored, so a
/// later call tries again.
#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    /// The library path is relative; only absolute paths are loaded.
    #[error("the ONNX Runtime library path is not absolute: {}", .0.display())]
    RelativePath(PathBuf),
    /// No file exists at the library path.
    #[error("no ONNX Runtime library at {}", .0.display())]
    Missing(PathBuf),
    /// The file exists but could not be loaded as ONNX Runtime.
    #[error("could not load ONNX Runtime from {}", path.display())]
    Load {
        /// The path that was tried.
        path: PathBuf,
        /// What the loader reported.
        #[source]
        source: ort::LoadDynamicError,
    },
    /// The library loaded but the environment could not be built.
    #[error("could not build the ONNX Runtime environment")]
    Environment(#[source] ort::Error),
    /// The caller's [`BeforeLoad`] hook failed; the library was not loaded.
    /// The message names no path: the path is a field for the caller.
    #[error("the step before loading ONNX Runtime failed")]
    BeforeLoad {
        /// The path the library was about to be loaded from.
        path: PathBuf,
        /// What the hook reported.
        #[source]
        source: std::io::Error,
    },
    /// A telemetry switch is not set to exactly `1`; the library was not
    /// loaded.
    #[error("environment variable {variable} must be exactly `1` before ONNX Runtime is loaded")]
    TelemetrySwitch {
        /// The first switch found missing or set to another value.
        variable: &'static str,
    },
}

static RUNTIME: OnceLock<OnnxRuntime> = OnceLock::new();
static INITIALISING: Mutex<()> = Mutex::new(());

/// Loads ONNX Runtime from `library` and builds the process's one
/// environment, named `garim`, with telemetry off.
///
/// Called once at start-up, not per frame. The process environment must
/// already hold `ORT_DISABLE_TELEMETRY=1` and `ORT_RUNNING_UNIT_TESTS=1`;
/// this function reads them and does not set them.
///
/// - The first library that loads is the one the process uses (`ort` keeps
///   it), even if the environment then fails and a later call names another
///   path.
/// - A later successful call returns the same runtime whatever path it is
///   given.
///
/// # Errors
///
/// [`RuntimeError::TelemetrySwitch`] when a switch is missing or not exactly
/// `1` (checked before the path, and not on a call after a success, which
/// returns the stored runtime), [`RuntimeError::RelativePath`] for a relative path,
/// [`RuntimeError::Missing`] for a missing file, [`RuntimeError::Load`] for
/// a file that cannot be loaded, and [`RuntimeError::Environment`] when the
/// environment cannot be built. A failure is returned and never stored.
///
/// # Panics
///
/// A library that loads but misbehaves can panic inside `ort`; the caller's
/// thread boundary catches that (track A2).
pub fn onnx_runtime(library: &Path) -> Result<&'static OnnxRuntime, RuntimeError> {
    onnx_runtime_with(library, std::env::var_os, no_hook)
}

/// What [`onnx_runtime_before_load`] calls with the library's path just
/// before the library is loaded.
///
/// It exists so that the host can prepare the load in a way only it may:
/// on Windows, `garim-app` narrows where the library's own imports are
/// searched before the library is loaded. This crate stays free of platform
/// code; it only guarantees when the hook runs. A plain function pointer:
/// it holds no state and is called at most once per attempt.
pub type BeforeLoad = fn(&Path) -> std::io::Result<()>;

/// [`onnx_runtime`], with `before_load` called on `library` immediately
/// before the library is loaded.
///
/// `before_load` runs under the same initialising lock, after the stored
/// runtime is checked for and after the telemetry switches, the absolute
/// path and the file's existence are checked, with the very `&Path` the
/// library is then loaded from. It is not called when one of those checks
/// fails, nor when a runtime is already built (that one is returned).
///
/// # Errors
///
/// As [`onnx_runtime`], and [`RuntimeError::BeforeLoad`] when `before_load`
/// returns an error: the library is then not loaded, nothing is stored, and
/// a later call tries again (and calls the hook again).
///
/// # Panics
///
/// As [`onnx_runtime`]; a panic in `before_load` reaches the caller.
pub fn onnx_runtime_before_load(
    library: &Path,
    before_load: BeforeLoad,
) -> Result<&'static OnnxRuntime, RuntimeError> {
    onnx_runtime_with(library, std::env::var_os, before_load)
}

/// The hook of [`onnx_runtime`], which has nothing to prepare.
fn no_hook(_: &Path) -> std::io::Result<()> {
    Ok(())
}

/// [`onnx_runtime_before_load`] with the environment read through `lookup`,
/// so the switch check can be tested without changing the process
/// environment.
#[expect(
    clippy::disallowed_methods,
    reason = "the one function that may initialise ONNX Runtime (ADR-0007)"
)]
fn onnx_runtime_with(
    library: &Path,
    lookup: impl Fn(&'static str) -> Option<OsString>,
    before_load: BeforeLoad,
) -> Result<&'static OnnxRuntime, RuntimeError> {
    let _guard = INITIALISING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(runtime) = RUNTIME.get() {
        return Ok(runtime);
    }
    for variable in TELEMETRY_SWITCHES {
        if lookup(variable).as_deref() != Some(OsStr::new("1")) {
            return Err(RuntimeError::TelemetrySwitch { variable });
        }
    }
    if !library.is_absolute() {
        return Err(RuntimeError::RelativePath(library.to_path_buf()));
    }
    if !library.is_file() {
        return Err(RuntimeError::Missing(library.to_path_buf()));
    }
    before_load(library).map_err(|source| RuntimeError::BeforeLoad {
        path: library.to_path_buf(),
        source,
    })?;
    let environment = ort::init_from(library)
        .map_err(|source| RuntimeError::Load {
            path: library.to_path_buf(),
            source,
        })?
        .with_name("garim")
        .with_telemetry(false)
        .build()
        .map_err(RuntimeError::Environment)?;
    let runtime = RUNTIME.get_or_init(|| OnnxRuntime { environment });
    tracing::info!("ONNX Runtime initialised");
    Ok(runtime)
}

/// A session of `runtime` over the model bytes `model` that runs on the
/// calling thread: one intra-op thread, no spinning. Every model Garim runs
/// is loaded through this one function, so all sessions share the one
/// environment built above. `commit_from_memory` rather than
/// `commit_from_memory_directly`: the session must not borrow `model`.
pub(crate) fn load_session(
    runtime: &OnnxRuntime,
    model: &[u8],
) -> Result<ort::session::Session, ort::Error> {
    ort::session::Session::builder(runtime.environment())?
        .with_intra_threads(1)?
        .with_intra_op_spinning(false)?
        .commit_from_memory(model)
}

/// Where a session's model runs. Only [`crate::MulticlassSegmenter`] takes
/// one; every other model is loaded by `load_session` and runs on the CPU.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Provider<'a> {
    /// ONNX Runtime's CPU provider, as every model Garim runs: one intra-op
    /// thread, no spinning.
    Cpu,
    /// ONNX Runtime's CoreML provider (ADR-0028, amendment of 2026-12-14):
    /// the ML Program format on the CPU and GPU, asked for with
    /// `error_on_failure`, so a library or system without CoreML fails the
    /// build instead of running on the CPU unseen. A registered provider may
    /// still leave some nodes to the CPU provider; nothing here can tell.
    CoreMl {
        /// The directory the runtime keeps its converted and compiled model
        /// in. The caller makes it, names it after the model's bytes and
        /// the settings (the runtime's own cache key is weaker), and
        /// removes it; this crate only hands it on. Must be UTF-8.
        cache: &'a Path,
    },
}

/// A session of `runtime` over `model` that runs on `provider`. For
/// [`Provider::Cpu`] it is exactly [`load_session`]. For
/// [`Provider::CoreMl`] the same builder with the CoreML provider as the
/// measurement chose it (ML Program, CPU and GPU), its cache directory,
/// and `error_on_failure`; a cache path that is not UTF-8 is refused
/// before anything is built, never passed on changed.
pub(crate) fn load_session_on(
    runtime: &OnnxRuntime,
    model: &[u8],
    provider: Provider<'_>,
) -> Result<ort::session::Session, ort::Error> {
    use ort::ep::{CoreML, coreml};
    let cache = match provider {
        Provider::Cpu => return load_session(runtime, model),
        Provider::CoreMl { cache } => cache
            .to_str()
            .ok_or_else(|| ort::Error::new("the CoreML cache path is not UTF-8"))?,
    };
    let core_ml = CoreML::default()
        .with_model_format(coreml::ModelFormat::MLProgram)
        .with_compute_units(coreml::ComputeUnits::CPUAndGPU)
        .with_model_cache_dir(cache)
        .build()
        .error_on_failure();
    let session = ort::session::Session::builder(runtime.environment())?
        .with_intra_threads(1)?
        .with_intra_op_spinning(false)?
        .with_execution_providers([core_ml])
        .map_err(ort::Error::<()>::from)?
        .commit_from_memory(model)?;
    tracing::info!("an inference session was made with the CoreML provider");
    Ok(session)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Absolute, exists, and is text: the loader refuses it without creating
    /// an environment, so these tests never fill `RUNTIME`.
    fn not_a_library() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")
    }

    /// `1` for every switch except `name`, which gets `value`.
    fn switches_with(
        name: &'static str,
        value: Option<&'static str>,
    ) -> impl Fn(&'static str) -> Option<OsString> {
        move |asked| {
            if asked == name {
                value.map(OsString::from)
            } else {
                Some(OsString::from("1"))
            }
        }
    }

    #[test]
    fn a_missing_switch_is_refused_before_the_loader() {
        for name in TELEMETRY_SWITCHES {
            match onnx_runtime_with(&not_a_library(), switches_with(name, None), no_hook) {
                Err(RuntimeError::TelemetrySwitch { variable }) => assert_eq!(variable, name),
                other => panic!("{name} missing: expected TelemetrySwitch, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_missing_switch_is_refused_before_the_path_checks() {
        for name in TELEMETRY_SWITCHES {
            match onnx_runtime_with(
                Path::new("libonnxruntime.dylib"),
                switches_with(name, None),
                no_hook,
            ) {
                Err(RuntimeError::TelemetrySwitch { variable }) => assert_eq!(variable, name),
                other => panic!("{name} missing: expected TelemetrySwitch, got {other:?}"),
            }
        }
    }

    #[test]
    fn only_the_exact_value_1_passes() {
        for name in TELEMETRY_SWITCHES {
            for value in ["", "0", "true", "1 ", " 1", "11"] {
                match onnx_runtime_with(&not_a_library(), switches_with(name, Some(value)), no_hook)
                {
                    Err(RuntimeError::TelemetrySwitch { variable }) => assert_eq!(variable, name),
                    other => panic!("{name}={value:?}: expected TelemetrySwitch, got {other:?}"),
                }
            }
        }
    }

    #[test]
    fn both_switches_set_reach_the_loader() {
        let library = not_a_library();
        match onnx_runtime_with(&library, |_| Some(OsString::from("1")), no_hook) {
            Err(RuntimeError::Load { path, .. }) => assert_eq!(path, library),
            other => panic!("expected Load, got {other:?}"),
        }
    }

    fn both_switches(_: &'static str) -> Option<OsString> {
        Some(OsString::from("1"))
    }

    #[test]
    fn the_hook_is_not_called_without_both_switches() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static CALLED: AtomicBool = AtomicBool::new(false);
        fn hook(_: &Path) -> std::io::Result<()> {
            CALLED.store(true, Ordering::SeqCst);
            Ok(())
        }
        for name in TELEMETRY_SWITCHES {
            let result = onnx_runtime_with(&not_a_library(), switches_with(name, None), hook);
            assert!(
                matches!(result, Err(RuntimeError::TelemetrySwitch { .. })),
                "{result:?}"
            );
        }
        assert!(!CALLED.load(Ordering::SeqCst));
    }

    #[test]
    fn the_hook_is_not_called_for_a_relative_path() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static CALLED: AtomicBool = AtomicBool::new(false);
        fn hook(_: &Path) -> std::io::Result<()> {
            CALLED.store(true, Ordering::SeqCst);
            Ok(())
        }
        let result = onnx_runtime_with(Path::new("Cargo.toml"), both_switches, hook);
        assert!(
            matches!(result, Err(RuntimeError::RelativePath(_))),
            "{result:?}"
        );
        assert!(!CALLED.load(Ordering::SeqCst));
    }

    #[test]
    fn the_hook_is_not_called_for_a_missing_file() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static CALLED: AtomicBool = AtomicBool::new(false);
        fn hook(_: &Path) -> std::io::Result<()> {
            CALLED.store(true, Ordering::SeqCst);
            Ok(())
        }
        let missing = Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such-onnxruntime-library");
        let result = onnx_runtime_with(&missing, both_switches, hook);
        assert!(
            matches!(result, Err(RuntimeError::Missing(_))),
            "{result:?}"
        );
        assert!(!CALLED.load(Ordering::SeqCst));
    }

    #[test]
    fn the_hook_receives_the_library_path() {
        static SEEN: Mutex<Option<PathBuf>> = Mutex::new(None);
        fn hook(library: &Path) -> std::io::Result<()> {
            *SEEN.lock().unwrap() = Some(library.to_path_buf());
            Ok(())
        }
        let library = not_a_library();
        let result = onnx_runtime_with(&library, both_switches, hook);
        assert!(
            matches!(result, Err(RuntimeError::Load { .. })),
            "{result:?}"
        );
        assert_eq!(SEEN.lock().unwrap().as_deref(), Some(library.as_path()));
    }

    #[test]
    fn a_failed_hook_is_a_before_load_error() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static CALLED: AtomicBool = AtomicBool::new(false);
        fn hook(_: &Path) -> std::io::Result<()> {
            CALLED.store(true, Ordering::SeqCst);
            Err(std::io::Error::from_raw_os_error(126))
        }
        let library = not_a_library();
        match onnx_runtime_with(&library, both_switches, hook) {
            Err(error @ RuntimeError::BeforeLoad { .. }) => {
                assert!(!error.to_string().contains(&*library.to_string_lossy()));
                let RuntimeError::BeforeLoad { path, source } = error else {
                    unreachable!()
                };
                assert_eq!(path, library);
                assert_eq!(source.raw_os_error(), Some(126));
            }
            other => panic!("expected BeforeLoad, got {other:?}"),
        }
        assert!(CALLED.load(Ordering::SeqCst));
    }
}
