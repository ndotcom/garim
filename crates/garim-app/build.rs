// SPDX-License-Identifier: GPL-3.0-or-later
//! Delay-loads Media Foundation on Windows MSVC targets (ADR-0016,
//! amendment of 2026-12-01), so a system without it (Windows N without the
//! Media Feature Pack, a server without the feature) still starts the
//! process and the capture backend's gate can say no.
//! This package's binaries link the capture backend through
//! `garim-capture`, whose own build script cannot set linker arguments
//! for its dependents. The arguments are set here rather than in
//! `.cargo/config.toml`, because a `RUSTFLAGS` variable in the environment
//! replaces the configuration file's flags. The names are lowercase as
//! `windows-link` writes them (windows-rs issue 5442).
//!
//! On the same targets it gives `garim-app.exe` the app icon: it writes a
//! compiled resource file from `assets/icon/garim.ico`
//! (`build_icon_res.rs`) and hands it to the linker, so Windows shows the
//! icon wherever it reads the executable. The script prints nothing but
//! cargo instructions; a failure is returned as an error.

#[path = "build_icon_res.rs"]
mod build_icon_res;

use std::path::PathBuf;

fn main() -> Result<(), String> {
    println!("cargo:rerun-if-changed=build.rs");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if os == "windows" && env == "msvc" {
        // The three libraries the backend imports. A binary that does not
        // reach the backend imports none of them, and the linker says so
        // with LNK4199 ("/DELAYLOAD ignored; no imports found"); one that
        // does must not.
        println!("cargo:rustc-link-arg=/DELAYLOAD:mf.dll");
        println!("cargo:rustc-link-arg=/DELAYLOAD:mfplat.dll");
        println!("cargo:rustc-link-arg=/DELAYLOAD:mfreadwrite.dll");
        // As a link argument: with `cargo:rustc-link-lib=delayimp`
        // instead, this package's `tests/delay_load.rs` binary was linked
        // with the `/DELAYLOAD` arguments but without `delayimp.lib`, and
        // failed to link.
        println!("cargo:rustc-link-arg=delayimp.lib");
        link_icon()?;
    }
    Ok(())
}

/// Writes `OUT_DIR/garim-icon.res` from the app icon and links it into the
/// binary `garim-app`.
fn link_icon() -> Result<(), String> {
    let manifest = env_path("CARGO_MANIFEST_DIR")?;
    let ico = manifest.join("../../assets/icon/garim.ico");
    let res = env_path("OUT_DIR")?.join("garim-icon.res");
    println!("cargo:rerun-if-changed={}", ico.display());
    println!("cargo:rerun-if-changed=build_icon_res.rs");
    let bytes = std::fs::read(&ico).map_err(|error| fault(&ico, &error.to_string()))?;
    let compiled = build_icon_res::icon_res(&bytes).map_err(|error| fault(&ico, &error))?;
    std::fs::write(&res, compiled).map_err(|error| fault(&res, &error.to_string()))?;
    // `garim-app` is the package's default binary name; if the binary were
    // ever named otherwise, cargo would reject this instruction loudly,
    // which is the right failure. The instruction applies only when
    // building the binary target `garim-app` (the Cargo Book: "only when
    // building the binary target with name BIN"). The whole value is one
    // linker argument, so a space in the path is safe.
    println!("cargo:rustc-link-arg-bin=garim-app={}", res.display());
    Ok(())
}

fn env_path(name: &str) -> Result<PathBuf, String> {
    std::env::var_os(name)
        .map(PathBuf::from)
        .ok_or_else(|| format!("garim-app build script: {name} is not set"))
}

fn fault(path: &std::path::Path, reason: &str) -> String {
    format!("garim-app build script: {}: {reason}", path.display())
}
