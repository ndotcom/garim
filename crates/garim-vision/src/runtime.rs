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
    onnx_runtime_with(library, std::env::var_os)
}

/// [`onnx_runtime`] with the environment read through `lookup`, so the
/// switch check can be tested without changing the process environment.
#[expect(
    clippy::disallowed_methods,
    reason = "the one function that may initialise ONNX Runtime (ADR-0007)"
)]
fn onnx_runtime_with(
    library: &Path,
    lookup: impl Fn(&'static str) -> Option<OsString>,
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
    let environment = ort::init_from(library)
        .map_err(|source| RuntimeError::Load {
            path: library.to_path_buf(),
            source,
        })?
        .with_name("garim")
        .with_telemetry(false)
        .build()
        .map_err(RuntimeError::Environment)?;
    Ok(RUNTIME.get_or_init(|| OnnxRuntime { environment }))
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
            match onnx_runtime_with(&not_a_library(), switches_with(name, None)) {
                Err(RuntimeError::TelemetrySwitch { variable }) => assert_eq!(variable, name),
                other => panic!("{name} missing: expected TelemetrySwitch, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_missing_switch_is_refused_before_the_path_checks() {
        for name in TELEMETRY_SWITCHES {
            match onnx_runtime_with(Path::new("libonnxruntime.dylib"), switches_with(name, None)) {
                Err(RuntimeError::TelemetrySwitch { variable }) => assert_eq!(variable, name),
                other => panic!("{name} missing: expected TelemetrySwitch, got {other:?}"),
            }
        }
    }

    #[test]
    fn only_the_exact_value_1_passes() {
        for name in TELEMETRY_SWITCHES {
            for value in ["", "0", "true", "1 ", " 1", "11"] {
                match onnx_runtime_with(&not_a_library(), switches_with(name, Some(value))) {
                    Err(RuntimeError::TelemetrySwitch { variable }) => assert_eq!(variable, name),
                    other => panic!("{name}={value:?}: expected TelemetrySwitch, got {other:?}"),
                }
            }
        }
    }

    #[test]
    fn both_switches_set_reach_the_loader() {
        let library = not_a_library();
        match onnx_runtime_with(&library, |_| Some(OsString::from("1"))) {
            Err(RuntimeError::Load { path, .. }) => assert_eq!(path, library),
            other => panic!("expected Load, got {other:?}"),
        }
    }
}
