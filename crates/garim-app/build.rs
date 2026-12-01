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

fn main() {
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
    }
}
