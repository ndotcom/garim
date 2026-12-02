// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's tray app and window, and its settings.
//!
//! Invariants: the updater is the only networked module, off until the user
//! enables it; no telemetry; user-visible text comes from `fluent`.

// Linked now so every CI system builds the dependency tree ADR-0007 and ADR-0008 approved; each line goes when the crate first uses the dependency.
use eframe as _;
use fluent_bundle as _;
use garim_capture as _;
use garim_render as _;
use garim_vcam as _;
use garim_vision as _;
use tracing as _;
use tracing_subscriber as _;
use tray_icon as _;

use std::process::ExitCode;

fn main() -> ExitCode {
    // First, in every build profile: ONNX Runtime's telemetry switches,
    // overwriting whatever the environment held (ADR-0007). Nothing may
    // come before this block; a test below reads this file to check.
    // SAFETY: `set_var` needs no concurrent reader of the environment. No
    // Garim code runs before this block. macOS: one thread at this line
    // (counted with lldb, debug build). Windows: the standard library
    // documents the call as "always sound to call on Windows, in
    // single-threaded and multi-threaded programs". Linux: one thread at
    // this line (counted with gdb, debug build, aarch64 container,
    // 2026-12-01).
    unsafe {
        std::env::set_var("ORT_DISABLE_TELEMETRY", "1");
        std::env::set_var("ORT_RUNNING_UNIT_TESTS", "1");
    }
    // Core dumps and error-report memory off (ADR-0018); never panics.
    let hardened = garim_app::harden::harden();
    garim_app::start::logging();
    garim_app::start::report(&hardened);
    // ADR-0010: on Linux the first process image ends inside this call and
    // the program starts again from the top with a corrected environment,
    // so nothing that must happen once per start may come before it.
    let environment = garim_app::platform::settle_start_environment();
    garim_app::start::run(
        std::env::args_os().skip(1),
        cfg!(debug_assertions),
        &hardened,
        &environment,
        open_window,
        take_instance_lock,
        &mut std::io::stderr(),
    )
}

/// Takes the one-instance lock beside the settings file, waiting about a
/// second for a Garim that is quitting (`instance`). Called only by a
/// window start, after the Linux restart, so the first process image never
/// holds it.
fn take_instance_lock() -> Result<garim_app::instance::InstanceLock, garim_app::instance::Refusal> {
    use garim_app::instance;
    let settings = garim_app::settings::default_path();
    let dir = settings.as_deref().and_then(std::path::Path::parent);
    instance::acquire(dir, instance::ATTEMPTS, &mut || {
        std::thread::sleep(instance::PAUSE);
    })
}

/// Opens the window with the user's settings, in the language they stored
/// (or the system's, by default), and the camera loop's source with the
/// runtime and model at `paths` (a development build's `--onnxruntime` and
/// `--model`) or the installation's; returns 1 when the window could not
/// be opened.
fn open_window(
    settled: &garim_app::platform::Settled,
    paths: Option<garim_app::install::Paths>,
) -> ExitCode {
    use garim_app::i18n;
    use garim_app::settings::{self, UserSettings};
    let save_path = settings::default_path();
    let user = save_path
        .as_deref()
        .map_or_else(UserSettings::default, settings::load);
    let system_languages = i18n::system_languages();
    let locale = i18n::resolve(user.language, &system_languages);
    let source = garim_app::source::RealSource::new(paths);
    let parts = garim_app::window::Parts {
        strings: i18n::Strings::new(locale),
        system_languages,
        whole_frame_picture: source.has_whole_frame_picture(),
        source: Box::new(source),
        user,
        save_path,
        // Asked here, once, before the window opens: on Linux the read may
        // wait for the portal up to its bound, and a read that ran out of
        // time leaves its thread behind (ADR-0010's amendment).
        fallback_theme: fallback_theme_for(garim_app::platform::system_theme(settled)),
    };
    match garim_app::window::run(settled, parts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // eframe reports window-system and GL errors: they carry no user
            // data, and may name a system library.
            tracing::error!(%error, "the window could not be opened");
            ExitCode::FAILURE
        }
    }
}

/// The window's theme for when the system reports none, from the system's
/// colour scheme.
fn fallback_theme_for(scheme: garim_app::platform::Scheme) -> egui::Theme {
    match scheme {
        garim_app::platform::Scheme::Dark => egui::Theme::Dark,
        garim_app::platform::Scheme::Light => egui::Theme::Light,
    }
}

#[cfg(test)]
mod tests {
    /// `main`'s body, without comments and whitespace, from its opening
    /// brace on.
    fn mains_body() -> String {
        let source: String = include_str!("main.rs")
            .lines()
            .map(|line| line.split("//").next().unwrap_or(""))
            .collect();
        let compact: String = source.chars().filter(|c| !c.is_whitespace()).collect();
        let start = compact.find("fnmain()").unwrap();
        let brace = start + compact[start..].find('{').unwrap();
        compact[brace + 1..].to_string()
    }

    /// Nothing, in any build profile, may come before the switches
    /// (ADR-0007): no thread may exist yet when `set_var` runs.
    #[test]
    fn the_switches_are_mains_first_statement() {
        let expected = concat!(
            "unsafe{",
            "std::env::set_var(\"ORT_DISABLE_TELEMETRY\",\"1\");",
            "std::env::set_var(\"ORT_RUNNING_UNIT_TESTS\",\"1\");",
            "}"
        );
        let body = mains_body();
        assert!(body.starts_with(expected), "main begins with: {body:.200}");
    }

    /// A release build accepts no development argument (ADR-0019), so
    /// `main` passes the build's own setting, not a constant.
    #[test]
    fn main_accepts_development_arguments_only_with_debug_assertions() {
        let body = mains_body();
        let main_only = body.split("#[cfg(test)]").next().unwrap_or("");
        let expected = "start::run(std::env::args_os().skip(1),cfg!(debug_assertions),&hardened";
        assert!(main_only.contains(expected), "main is: {main_only}");
    }

    /// ADR-0010: the environment is settled after `harden` (which must run
    /// before any thread, and the settling starts one) and its report, and
    /// before the mode runs, since the first process image ends there.
    #[test]
    fn main_settles_the_environment_after_hardening_and_before_run() {
        let body = mains_body();
        let main_only = body.split("#[cfg(test)]").next().unwrap_or("");
        let positions: Vec<Option<usize>> = [
            "harden::harden()",
            "start::report(",
            "platform::settle_start_environment()",
            "start::run(",
        ]
        .iter()
        .map(|call| main_only.find(call))
        .collect();
        assert!(
            positions.iter().all(Option::is_some),
            "main is: {main_only}"
        );
        assert!(positions.is_sorted(), "main is: {main_only}");
        // `mains_body` strips only `//` comments; a block comment could
        // hide a call from the checks below.
        assert!(!main_only.contains("/*"), "main is: {main_only}");
        // `mains_body` drops what follows `//` on each line, so a call
        // commented out that way cannot stand in for this statement.
        assert!(
            main_only.contains("letenvironment=garim_app::platform::settle_start_environment();"),
            "main is: {main_only}"
        );
        // `&environment` is passed right after `&hardened`.
        assert!(
            main_only.contains(",&hardened,&environment,"),
            "main is: {main_only}"
        );
    }

    /// The window's locale comes from the stored 언어, with the system's
    /// languages read once and handed to the window for its note.
    #[test]
    fn the_window_opens_in_the_stored_language() {
        let compact: String = include_str!("main.rs")
            .lines()
            .map(|line| line.split("//").next().unwrap_or(""))
            .collect::<String>()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let start = compact.find("fnopen_window(").unwrap();
        let body = &compact[start..compact.find("#[cfg(test)]").unwrap()];
        for expected in [
            "letsystem_languages=i18n::system_languages();",
            "letlocale=i18n::resolve(user.language,&system_languages);",
            "strings:i18n::Strings::new(locale),system_languages,",
        ] {
            assert!(body.contains(expected), "open_window is: {body}");
        }
    }

    #[test]
    fn the_systems_scheme_becomes_the_windows_fallback_theme() {
        use garim_app::platform::Scheme;
        assert_eq!(super::fallback_theme_for(Scheme::Dark), egui::Theme::Dark);
        assert_eq!(super::fallback_theme_for(Scheme::Light), egui::Theme::Light);
    }

    /// The start lines go to standard error, the one place a user can read
    /// them when no window can exist. The one-instance lock is passed
    /// right before them, after the opener.
    #[test]
    fn main_writes_the_start_lines_to_standard_error() {
        let body = mains_body();
        let main_only = body.split("#[cfg(test)]").next().unwrap_or("");
        let call = main_only.replace(",)", ")");
        assert!(
            call.contains(",&mutstd::io::stderr())"),
            "main is: {main_only}"
        );
        assert!(
            call.contains(",open_window,take_instance_lock,&mutstd::io::stderr())"),
            "main is: {main_only}"
        );
    }
}
