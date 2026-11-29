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

/// Why ONNX Runtime could not be initialised. The caller falls back to
/// `tract` (ADR-0007); none of these is stored, so a later call tries again.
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
}

static RUNTIME: OnceLock<OnnxRuntime> = OnceLock::new();
static INITIALISING: Mutex<()> = Mutex::new(());

/// Loads ONNX Runtime from `library` and builds the process's one
/// environment, named `garim`, with telemetry off.
///
/// Called once at start-up, not per frame.
///
/// - The first library that loads is the one the process uses (`ort` keeps
///   it), even if the environment then fails and a later call names another
///   path.
/// - A later successful call returns the same runtime whatever path it is
///   given.
///
/// # Errors
///
/// [`RuntimeError::RelativePath`] for a relative path,
/// [`RuntimeError::Missing`] for a missing file, [`RuntimeError::Load`] for
/// a file that cannot be loaded, and [`RuntimeError::Environment`] when the
/// environment cannot be built. A failure is returned and never stored.
///
/// # Panics
///
/// A library that loads but misbehaves can panic inside `ort`; the caller's
/// thread boundary catches that (track A2).
#[expect(
    clippy::disallowed_methods,
    reason = "the one function that may initialise ONNX Runtime (ADR-0007)"
)]
pub fn onnx_runtime(library: &Path) -> Result<&'static OnnxRuntime, RuntimeError> {
    let _guard = INITIALISING.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(runtime) = RUNTIME.get() {
        return Ok(runtime);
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
