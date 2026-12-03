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

/// First refuses a process that may not feed the camera
/// (`garim_vcam::may_feed`, ADR-0021, "Who may feed") with
/// `Refusal::BelowMedium`, without trying the lock, so such a process
/// never holds it against a proper start. Otherwise takes the one-instance
/// lock beside the settings file, waiting about a second for a Garim that
/// is quitting (`instance`). Called only by a window start or a start by a
/// camera reader, after the Linux restart, so the first process image
/// never holds it.
fn take_instance_lock() -> Result<garim_app::instance::InstanceLock, garim_app::instance::Refusal> {
    if !garim_vcam::may_feed() {
        return Err(garim_app::instance::Refusal::BelowMedium);
    }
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
/// be opened, after telling the user where `platform::tell_window_failed`
/// can.
fn open_window(
    settled: &garim_app::platform::Settled,
    paths: Option<garim_app::install::Paths>,
) -> ExitCode {
    use garim_app::i18n;
    use garim_app::keeper::CameraChoice;
    use garim_app::settings::{self, UserSettings};
    let save_path = settings::default_path();
    let user = save_path
        .as_deref()
        .map_or_else(UserSettings::default, settings::load);
    let camera = save_path
        .as_deref()
        .map_or(CameraChoice::Automatic, settings::load_camera);
    let system_languages = i18n::system_languages();
    let locale = i18n::resolve(user.language, &system_languages);
    // The system's answer is passed in as a value; the source does not ask
    // the `platform` module.
    let source = garim_app::source::RealSource::new(paths).with_reader_demand(
        garim_app::platform::reader_demand(garim_app::platform::SYSTEM),
    );
    let parts = garim_app::window::Parts {
        strings: i18n::Strings::new(locale),
        system_languages,
        whole_frame_picture: source.has_whole_frame_picture(),
        source: Box::new(source),
        user,
        camera,
        save_path,
        // Asked here, once, before the window opens: on Linux the read may
        // wait for the portal up to its bound, and a read that ran out of
        // time leaves its thread behind (ADR-0010's amendment).
        fallback_theme: fallback_theme_for(garim_app::platform::system_theme(settled)),
    };
    // Resolved before `run` takes the strings, in the language the window
    // would have used: the message that says it could not be opened.
    let failed_title = parts.strings.label("window-app-name");
    let failed_text = parts.strings.label("window-failed-text");
    match garim_app::window::run(settled, parts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failed) => {
            // eframe's errors carry no user data, and may name a system
            // library. Logged first: a box left open must not hold it back.
            tracing::error!(
                error = %failed.error,
                opened = failed.opened,
                "the window could not be opened"
            );
            if failed.drawing_surface_could_not_be_made() {
                garim_app::platform::tell_window_failed(&failed_title, &failed_text);
            }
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

    /// The chosen camera is read from the same file as the settings and
    /// handed to the window in its parts, the one way it reaches the
    /// keeper's spawn: the window reads no settings file itself.
    #[test]
    fn the_window_opens_with_the_stored_camera() {
        // Both line endings, so a CRLF checkout (Windows) reads the same.
        for ending in ["\n", "\r\n"] {
            let main = with_ending(include_str!("main.rs"), ending);
            let file = compact_outside_tests(&main);
            let start = file.find("fnopen_window(").unwrap();
            let body = &file[start..];
            let expected = concat!(
                "letcamera=save_path",
                ".as_deref()",
                ".map_or(CameraChoice::Automatic,settings::load_camera);"
            );
            assert!(body.contains(expected), "open_window is: {body}");
            assert!(body.contains("camera,save_path,"), "open_window is: {body}");
            let window = with_ending(include_str!("window/app.rs"), ending);
            let run = run_of(&window);
            let whole = run.contains("keeper_and_saved(") && run.contains("Box::new(app)");
            assert!(whole, "{ending:?}: not run's whole body: {run}");
            // A slice that missed run's closing line runs on to the end of
            // the file: `run` is about 50 lines long.
            let count = run.lines().count();
            assert!(count < 100, "{ending:?}: {count} lines, not run's alone");
            assert!(!run.contains("load_camera"), "run reads the file: {run}");
        }
    }

    /// `text` with every line ending made `ending`, whatever the checkout
    /// gave it (LF, or CRLF on a Windows checkout).
    fn with_ending(text: &str, ending: &str) -> String {
        text.replace("\r\n", "\n").replace('\n', ending)
    }

    /// The lines of `window` from the one that starts `pub fn run(` to the
    /// first line that is exactly `}`, the end of that function; read by
    /// lines, so it does not depend on the file's line endings.
    fn run_of(window: &str) -> String {
        window
            .lines()
            .skip_while(|line| !line.starts_with("pub fn run("))
            .take_while(|line| *line != "}")
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// ADR-0021, "Who may feed": a process that may not feed is refused
    /// before the lock is tried, so it never holds the lock against a
    /// proper start. The check must be the body's first statement; one
    /// that ran after `instance::acquire` would fail here. Its other half,
    /// `a_host_started_below_medium_exits_before_the_instance_check` in
    /// `start.rs`, proves what a start does with the refusal.
    #[test]
    fn the_lock_is_not_tried_below_medium() {
        let file = compact_outside_tests(include_str!("main.rs"));
        let start = file.find("fntake_instance_lock()").unwrap();
        let brace = start + file[start..].find('{').unwrap();
        let body = &file[brace + 1..];
        let expected = concat!(
            "if!garim_vcam::may_feed(){",
            "returnErr(garim_app::instance::Refusal::BelowMedium);",
            "}"
        );
        assert!(
            body.starts_with(expected),
            "take_instance_lock begins with: {body:.200}"
        );
        assert!(!body.contains("/*"), "{body:.400}");
    }

    /// `text` without `//` comments and whitespace, cut at `#[cfg(test)]`
    /// so no test's text counts.
    fn compact_outside_tests(text: &str) -> String {
        let compact: String = text
            .lines()
            .map(|line| line.split("//").next().unwrap_or(""))
            .collect::<String>()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        compact
            .split("#[cfg(test)]")
            .next()
            .unwrap_or("")
            .to_owned()
    }

    /// The window's failure is logged before the message box, so a box
    /// left open holds nothing back, and the box is shown only for a
    /// drawing surface that could not be made.
    #[test]
    fn the_failure_is_logged_before_the_user_is_told() {
        let file = compact_outside_tests(include_str!("main.rs"));
        let start = file.find("fnopen_window(").unwrap();
        let body = &file[start..];
        let positions: Vec<Option<usize>> = [
            "tracing::error!(error=%failed.error,opened=failed.opened,",
            "iffailed.drawing_surface_could_not_be_made(){",
            // Assembled, so this text is not one more call site for
            // `the_message_box_is_called_once_and_from_no_test`.
            concat!(
                "garim_app::platform::tell_window",
                "_failed(&failed_title,&failed_text);"
            ),
            "ExitCode::FAILURE",
        ]
        .iter()
        .map(|call| body.find(call))
        .collect();
        assert!(positions.iter().all(Option::is_some), "{body}");
        assert!(positions.is_sorted(), "{body}");
        assert!(!body.contains("/*"), "{body}");
    }

    /// Every `.rs` file of the crate (sources, tests, examples, benches),
    /// tests included, without `//` comments and whitespace.
    fn crate_sources() -> Vec<String> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut pending: Vec<_> = ["src", "tests", "examples", "benches"]
            .iter()
            .map(|dir| root.join(dir))
            .collect();
        let mut texts = Vec::new();
        while let Some(path) = pending.pop() {
            if path.is_dir() {
                pending.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                let compact: String = text
                    .lines()
                    .map(|line| line.split("//").next().unwrap_or(""))
                    .collect::<String>()
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .collect();
                texts.push(compact);
            }
        }
        texts
    }

    /// The message box is reached from one place, `open_window`, and from
    /// no test, example or bench; `platform` makes each of its three system
    /// calls once. The names are assembled with `concat!` so this test's
    /// own text does not count. A `use` line names a function without a
    /// parenthesis, so only call sites and definitions are counted.
    #[test]
    fn the_message_box_is_called_once_and_from_no_test() {
        let sources = crate_sources();
        let count = |name: &str| -> usize { sources.iter().map(|s| s.matches(name).count()).sum() };
        // Its definition and its Windows body's, the dispatch in
        // `platform`, and `open_window`'s call.
        assert_eq!(count(concat!("tell_window", "_failed(")), 4);
        let main = compact_outside_tests(include_str!("main.rs"));
        assert_eq!(main.matches(concat!("tell_window", "_failed(")).count(), 1);
        for call in [
            concat!("MessageBox", "W("),
            concat!("GetProcessWindow", "Station("),
            concat!("GetUserObjectInformation", "W("),
        ] {
            assert_eq!(count(call), 1, "{call}");
        }
        // The window-station query: its definition and its one call, so no
        // test reaches the real query either.
        assert_eq!(count(concat!("station", "_flags(")), 2);
    }

    /// A reader's demand is the system's answer, passed to the real source
    /// in one place, `open_window`. Scanned: every `.rs` file under `src`,
    /// `examples` and `benches` other than a `tests.rs`, each cut at its
    /// first `#[cfg(test)]` (`compact_outside_tests`); in that text the
    /// method form occurs once and the path form (`Type::with_reader_demand(`)
    /// never, so no second call there can hard-code the value. The names
    /// are assembled with `concat!` so this test's own text does not count.
    #[test]
    fn the_source_is_given_the_systems_reader_demand() {
        let call = concat!(".with_reader", "_demand(");
        let path_call = concat!("::with_reader", "_demand(");
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut pending: Vec<_> = ["src", "examples", "benches"]
            .iter()
            .map(|dir| root.join(dir))
            .collect();
        let (mut count, mut path_count) = (0, 0);
        while let Some(path) = pending.pop() {
            if path.is_dir() {
                pending.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            } else if path.extension().is_some_and(|ext| ext == "rs") && !path.ends_with("tests.rs")
            {
                let text = compact_outside_tests(&std::fs::read_to_string(&path).unwrap());
                count += text.matches(call).count();
                path_count += text.matches(path_call).count();
            }
        }
        assert_eq!(count, 1, "{call} outside tests");
        assert_eq!(path_count, 0, "{path_call} outside tests");
        let file = compact_outside_tests(include_str!("main.rs"));
        let start = file.find("fnopen_window(").unwrap();
        let end = start + file[start..].find("fnfallback_theme_for(").unwrap();
        let expected = concat!(
            "letsource=garim_app::source::RealSource::new(paths)",
            ".with_reader",
            "_demand(garim_app::platform::reader_demand(garim_app::platform::SYSTEM));"
        );
        // rustfmt adds a trailing comma when it wraps the argument.
        let body = file[start..end].replace(",)", ")");
        assert!(body.contains(expected), "{body}");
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
