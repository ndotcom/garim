// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's tray app and window, and its settings.
//!
//! Invariants: the updater is the only networked module, off until the user
//! enables it; no telemetry; user-visible text comes from `fluent`.

// No console window on Windows (ignored on other systems). Not for the
// bin target's own unit tests, which stay console programs.
#![cfg_attr(not(test), windows_subsystem = "windows")]

// Linked now so every CI system builds the dependency tree ADR-0007 and ADR-0008 approved; each line goes when the crate first uses the dependency.
use eframe as _;
use fluent_bundle as _;
use garim_render as _;
use garim_vision as _;
use tracing as _;
use tracing_subscriber as _;
use tray_icon as _;

use std::process::ExitCode;

use garim_app::start::Start;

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
    // A capture process (ADR-0032) is this executable started by a host
    // with one argument: it becomes that here, before anything of the
    // application exists, and never returns.
    let mut arguments = std::env::args_os().skip(1);
    let first = arguments.next();
    if let Some(token) =
        garim_capture::capture_process::requested(first.as_deref(), arguments.next().is_some())
    {
        let hardened = garim_app::harden::complete_for_capture(hardened);
        garim_capture::capture_process::enter(token, hardened.for_capture());
    }
    // A start from a terminal joins that terminal, so the log shows there
    // (Windows; nothing elsewhere). Not a start by the camera filter: its
    // parent is the application reading Garim Camera, and the filter
    // gives the host nothing of that application's on purpose.
    if garim_app::start::parse(std::env::args_os().skip(1), false)
        != Ok(garim_app::start::Mode::ByCamera)
    {
        garim_app::platform::attach_parent_console();
    }
    // On Windows Garim's own records also go to a file under the
    // configuration directory while the one-instance lock is held: a start
    // from Explorer has no standard error. Making the slot opens nothing.
    let failed_steps = hardened
        .steps()
        .filter(|(_, outcome)| matches!(outcome, garim_app::harden::Outcome::Failed(_)))
        .count();
    let log = match garim_app::platform::SYSTEM {
        garim_app::platform::System::Windows => {
            garim_app::log_file::LogSlot::new(garim_app::log_file::directory(), failed_steps)
        }
        _ => garim_app::log_file::LogSlot::off(),
    };
    garim_app::start::logging(log.clone());
    garim_app::start::report(&hardened);
    // ADR-0010: on Linux the first process image ends inside this call and
    // the program starts again from the top with a corrected environment,
    // so nothing that must happen once per start may come before it.
    let environment = garim_app::platform::settle_start_environment();
    // The lock step is inside `run`; nothing before it may touch AppKit or
    // Launch Services (see `take_instance_lock`). The system reads of a
    // start by a camera reader are written inside the call, so nothing new
    // stands before it.
    garim_app::start::run(
        std::env::args_os().skip(1),
        cfg!(debug_assertions),
        &hardened,
        &environment,
        &log,
        |s, p, l, o| open_window(s, p, l, o, Kind::Window, &log),
        |s, l| open_window(s, None, l, None, Kind::Camera, &log),
        garim_app::start::CameraReads {
            event: || garim_vcam::take_launch_event(LAUNCH_EVENT_BOUND),
            console: garim_vcam::console_session,
        },
        take_instance_lock,
        &mut std::io::stderr(),
    )
}

/// The longest a start by a camera reader waits for the system's start
/// request. The request came within a second on the macOS lane's probes;
/// the answer is only logged, so a bound that runs out costs nothing else.
const LAUNCH_EVENT_BOUND: std::time::Duration = std::time::Duration::from_secs(2);

/// Which start opens the window: one that shows it, or one that a camera
/// reader caused, which opens it hidden.
#[derive(Clone, Copy)]
enum Kind {
    Window,
    Camera,
}

/// First refuses a process that may not feed the camera
/// (`garim_vcam::may_feed`, ADR-0021, "Who may feed") with
/// `Refusal::BelowMedium`, without trying the lock, so such a process
/// never holds it against a proper start. Then, for a window start only,
/// asks a Garim that already runs in this session to show its window
/// (Windows; ADR-0010): a refused process never opens that event, and a
/// start by the camera never sets it. Then takes the one-instance lock
/// beside the settings file, waiting up to three and a half seconds for a
/// Garim that is quitting, whose quit waits for its loop to stop
/// (`instance`); when the running Garim keeps it, the start ends
/// there. Called only by a window start or a start by a camera reader,
/// after the Linux restart, so the first process image never holds it.
///
/// Nothing before this step may touch AppKit or Launch Services: macOS
/// counts a started Garim as launched only at a step after this one, so a
/// Garim that restarts itself hears that its successor started only once
/// the successor has tried the lock, and then reads whether a successor
/// lives from the lock being held (a source-order test in this file).
fn take_instance_lock(
    start: Start,
) -> Result<garim_app::instance::InstanceLock, garim_app::instance::Refusal> {
    if !garim_vcam::may_feed() {
        return Err(garim_app::instance::Refusal::BelowMedium);
    }
    if start == Start::Window {
        garim_app::platform::ask_running_instance_to_show();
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
/// runtime and the detector's model that `paths` names (a development
/// build's `--onnxruntime` and `--model`) or the installation's; returns 1
/// when the window could not
/// be opened, after telling the user where `platform::tell_window_failed`
/// can. With the Windows installer's `outcome` it opens on 버전, which says
/// it once. With [`Kind::Camera`] the window opens hidden, its source asks
/// nothing at a loop start, and it sweeps nothing until the user first
/// opens it. The window's restart empties `log` before it lets the lock go
/// and fills it again after it took it back.
fn open_window(
    settled: &garim_app::platform::Settled,
    paths: Option<garim_app::install::Paths>,
    lock: garim_app::instance::SharedLock,
    outcome: Option<garim_app::start::Token>,
    kind: Kind,
    log: &garim_app::log_file::LogSlot,
) -> ExitCode {
    use garim_app::i18n;
    use garim_app::keeper::CameraChoice;
    use garim_app::settings::{self, UserSettings};
    // Read here, after the lock step: nothing before it may touch AppKit
    // or Launch Services (see `take_instance_lock`).
    let marker = garim_app::platform::restart_marker();
    if marker.successor {
        tracing::info!(
            front = marker.activate,
            "started by a Garim that restarted itself"
        );
    }
    if let Some(start) = marker.update_start {
        tracing::info!(start = ?start, "started by an install");
    }
    // The kind of start is this process's own, never a word of the marker.
    let marker = garim_app::platform::RestartMarker {
        camera: matches!(kind, Kind::Camera),
        ..marker
    };
    let save_path = settings::default_path();
    let user = save_path
        .as_deref()
        .map_or_else(UserSettings::default, settings::load);
    let camera = save_path
        .as_deref()
        .map_or(CameraChoice::Automatic, settings::load_camera);
    let guide = save_path
        .as_deref()
        .map_or(settings::Guide::Pending, settings::load_guide);
    let system_languages = i18n::system_languages();
    let locale = i18n::resolve(user.language, &system_languages);
    // Asked of the paths before the source takes them: whether the window
    // may offer the background effects.
    let has_segmenter = garim_app::install::has_segmenter(paths.as_ref());
    // Decoded once, here, with the stored background picture and the
    // stored copy of the user's own picture from the settings' directory;
    // the source shares them with every cover it builds.
    let own_dir = save_path.as_deref().and_then(std::path::Path::parent);
    let artwork = garim_app::artwork::load_with(user.background_picture, own_dir);
    // The one line for a choice that cannot be drawn (the face is blurred):
    // `load` says nothing of a missing copy, which is the ordinary state of
    // a user who never chose a picture.
    if matches!(user.emoji, garim_render::EmojiChoice::Own(_))
        && artwork
            .as_ref()
            .is_ok_and(|artwork| artwork.own.current().is_none())
    {
        tracing::warn!("the own picture is chosen and none is held; a found face is blurred");
    }
    // The window installs picked pictures in the same slot the source's
    // covers read: taken before the artwork moves into the source.
    let backgrounds = artwork
        .as_ref()
        .ok()
        .map(|artwork| artwork.backgrounds.clone());
    let own = artwork.as_ref().ok().map(|artwork| artwork.own.clone());
    // The system's answer is passed in as a value; the source does not ask
    // the `platform` module. A start by a camera reader reads the driver
    // and camera access and asks neither at launch.
    let source = if marker.camera {
        garim_app::source::RealSource::for_camera_start(paths, artwork)
    } else {
        garim_app::source::RealSource::new(paths, artwork)
    }
    .with_reader_demand(garim_app::platform::reader_demand(
        garim_app::platform::SYSTEM,
    ));
    // Decodes the compiled-in keys and nothing else: no client, no
    // connection; 버전 draws the row when the keys decode (ADR-0026). The
    // system's answers on the automatic check and on which table of the
    // manifest this build reads are passed in as values. Whether this copy
    // runs from its installed place is read once, here: the handle's guard
    // and the window's Windows install read the same answer.
    let in_place = garim_app::platform::installed_place(garim_app::platform::SYSTEM) == Some(true);
    let updates = garim_app::updater::UpdateHandle::new(
        garim_app::platform::auto_update(garim_app::platform::SYSTEM),
        garim_app::platform::manifest_target(
            garim_app::platform::SYSTEM,
            garim_app::platform::ARCH,
        ),
        garim_app::platform::unasked_by(
            garim_app::platform::SYSTEM,
            in_place,
            !cfg!(debug_assertions),
        ),
    );
    // Only a start that opens the window's loop reaches this (ADR-0029).
    garim_app::platform::start_self_check(updates.self_check());
    // After the lock (ADR-0029, "Amendment, 2026-12-14 (fourth): which
    // start sweeps the update directory"), on a thread of its own, so the
    // window does not wait for it. A start by a camera reader sweeps when
    // the user first opens its window, through `clear_leftovers`.
    let sweep = if marker.camera {
        garim_app::platform::SweepHandle::none()
    } else {
        garim_app::platform::clear_update_leftovers()
    };
    let parts = garim_app::window::Parts {
        strings: i18n::Strings::new(locale),
        system_languages,
        whole_frame_picture: source.has_whole_frame_picture(),
        has_segmenter,
        backgrounds,
        own,
        // Taken before the source moves into the keeper.
        access: garim_app::window::CameraAccess::of(source.access_handle()),
        driver: garim_app::window::DriverSetupSeam::of(source.driver_setup()),
        updates: garim_app::window::UpdateSeam::of(updates),
        in_place,
        // The window releases and retakes the lock through it when Garim
        // restarts itself.
        restart: garim_app::window::RestartSeam::of(lock, marker, log.clone()),
        event_loop_hook: garim_app::platform::event_loop_hook(marker),
        source: Box::new(source),
        user,
        camera,
        save_path,
        guide,
        // Asked here, once, before the window opens: on Linux the read may
        // wait for the portal up to its bound, and a read that ran out of
        // time leaves its thread behind (ADR-0010's amendment).
        fallback_theme: fallback_theme_for(garim_app::platform::system_theme(settled)),
        // The system's theme and no refusal said: the development example
        // alone sets these otherwise. The main screen, or 버전 when the
        // installer's outcome is carried, so that it is said there.
        forced_theme: None,
        start: if outcome.is_some() {
            garim_app::window::StartScreen::Version
        } else {
            garim_app::window::StartScreen::Main
        },
        outcome,
        own_refused: None,
        install_shown: None,
        // The marker's facts as they are: whether the start shows its
        // window also needs the tray, which only the window knows
        // (ADR-0029, the amendment on what an unattended update start
        // shows).
        silent_successor: marker.silent,
        update_start: marker.update_start,
        sweep,
        camera_start: marker.camera,
        clear_leftovers: garim_app::platform::clear_update_leftovers,
        // The window's picture holds the camera's: the product never asks
        // for it.
        shot: None,
    };
    // Resolved before `run` takes the strings, in the language the window
    // would have used: the message that says it could not be opened.
    let failed_title = parts.strings.label("window-app-name");
    let failed_text = parts.strings.label("window-failed-text");
    match garim_app::window::run(settled, parts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failed) => {
            // The kind only, never eframe's text. Logged first: a box left
            // open must not hold it back.
            tracing::error!(
                kind = failed.error_kind(),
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

// The repository's scanner of Rust source text (the same file `garim-core`'s
// convention tests use): lexing, and the product code of a file with its
// test-only items removed. A plain comment: the file has its own inner docs.
#[cfg(test)]
#[path = "../../garim-core/tests/scan/mod.rs"]
mod scan;

#[cfg(test)]
mod tests {
    use super::scan::{
        Code, is_identifier, lex, past_group, skip_whitespace, without_test_items, word_at,
    };

    /// The product code of `main.rs` from `main`'s opening brace on, in the
    /// form [`compact_outside_tests`] gives (no comments, no whitespace, no
    /// test items).
    fn mains_body() -> String {
        let compact = compact_outside_tests(include_str!("main.rs"));
        assert_main_test_module_unread(&compact);
        let start = compact.find("fnmain()").unwrap();
        let brace = start + compact[start..].find('{').unwrap();
        compact[brace + 1..].to_string()
    }

    /// The sentinel of the guards that require a text in `main.rs`'s
    /// product code: `compact`, a rendering of `main.rs`, holds no function
    /// of its test module, so no needle can be met by test code.
    fn assert_main_test_module_unread(compact: &str) {
        assert!(
            !compact.contains("fnmains_body("),
            "main.rs's test module was read as product code"
        );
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
        let main_only = mains_body();
        let expected = "start::run(std::env::args_os().skip(1),cfg!(debug_assertions),&hardened";
        assert!(main_only.contains(expected), "main is: {main_only}");
    }

    /// ADR-0010: the environment is settled after `harden` (which must run
    /// before any thread, and the settling starts one) and its report, and
    /// before the mode runs, since the first process image ends there.
    #[test]
    fn main_settles_the_environment_after_hardening_and_before_run() {
        let main_only = mains_body();
        let positions: Vec<Option<usize>> = [
            "harden::harden()",
            "platform::attach_parent_console()",
            "start::logging(",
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
        // `mains_body` holds no comments, so a call commented out cannot
        // stand in for this statement.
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

    /// On Windows the product binary has no console of its own; a start
    /// from a terminal joins that terminal's console, and a start by the
    /// camera filter does not (its parent is the reading application). The
    /// gate asks the start parser's own rule, once, outside tests.
    #[test]
    fn main_joins_a_terminal_only_when_not_started_by_the_camera() {
        let gate = concat!(
            "ifgarim_app::start::parse(std::env::args_os().skip(1),false)",
            "!=Ok(garim_app::start::Mode::ByCamera)",
            "{garim_app::platform::attach_parent_console();}"
        );
        // Both line endings, so a CRLF checkout (Windows) reads the same.
        for ending in ["\n", "\r\n"] {
            let main = with_ending(include_str!("main.rs"), ending);
            let file = compact_outside_tests(&main);
            assert_eq!(file.matches(gate).count(), 1, "{ending:?}: {file:.2000}");
            let root = "#![cfg_attr(not(test),windows_subsystem=\"windows\")]";
            // At the crate root: before the first item.
            let first_item = file.find("useeframeas_;");
            assert!(file.find(root) < first_item, "{ending:?}: {file:.600}");
            assert!(file.contains(root), "{ending:?}: {file:.600}");
        }
        // After the start-up protection and the look for a capture start,
        // and right before logging, with nothing in between: an attribute
        // or a closure around the gate would break this sequence.
        let look = concat!(
            "letmutarguments=std::env::args_os().skip(1);",
            "letfirst=arguments.next();",
            "ifletSome(token)=garim_capture::capture_process::requested(",
            "first.as_deref(),arguments.next().is_some()){",
            "lethardened=garim_app::harden::complete_for_capture(hardened);",
            "garim_capture::capture_process::enter(token,hardened.for_capture());}"
        );
        let body = mains_body();
        let sequence =
            format!("lethardened=garim_app::harden::harden();{look}{gate}letfailed_steps=");
        assert!(body.contains(&sequence), "main is: {body:.1000}");
    }

    /// A capture start (ADR-0032) becomes the capture process before
    /// anything of the application exists: in `main`, read by lines, the
    /// look stands after the start-up protection and before the console,
    /// the log, the report, the settled environment and the start's own
    /// parse and run, and nothing of `garim_app` is called between the
    /// protection and the look.
    #[test]
    fn a_capture_process_is_entered_before_anything_of_the_application() {
        for ending in ["\n", "\r\n"] {
            let text = with_ending(include_str!("main.rs"), ending);
            let lines: Vec<&str> = text.lines().collect();
            // Exactly one `main` outside the tests module: a decoy placed
            // first would otherwise be the one every pin of `main` reads.
            let mains = lines
                .iter()
                .take_while(|line| line.trim() != "#[cfg(test)]")
                .filter(|line| line.starts_with("fn main("))
                .count();
            assert_eq!(mains, 1, "{ending:?}: lines beginning `fn main(`");
            let start = lines
                .iter()
                .position(|l| l.starts_with("fn main()"))
                .unwrap();
            // `main`'s closing brace is the first line that is exactly `}`.
            let length = lines[start..].iter().position(|l| *l == "}").unwrap();
            let body: Vec<&str> = lines[start..start + length]
                .iter()
                .map(|line| line.trim())
                .filter(|line| !line.starts_with("//"))
                .collect();
            let first = |needle: &str| body.iter().position(|line| line.contains(needle));
            let harden = first("garim_app::harden::harden()");
            let look = first("garim_capture::capture_process::requested(");
            assert!(harden.is_some() && harden < look, "{ending:?}: {body:#?}");
            let completed =
                first("let hardened = garim_app::harden::complete_for_capture(hardened);");
            let entered =
                first("garim_capture::capture_process::enter(token, hardened.for_capture());");
            assert!(look < completed, "{ending:?}: {body:#?}");
            assert!(completed < entered, "{ending:?}: {body:#?}");
            for later in [
                "attach_parent_console",
                "LogSlot",
                "start::logging",
                "start::report",
                "settle_start_environment",
                "start::parse",
                "start::run",
            ] {
                let at = first(later);
                assert!(
                    at.is_some() && entered < at,
                    "{ending:?}: {later}: {body:#?}"
                );
            }
            for line in &body[harden.unwrap() + 1..look.unwrap()] {
                assert!(
                    !line.contains("garim_app::"),
                    "{ending:?}: `{line}` before the look"
                );
            }
        }
    }

    /// The window's locale comes from the stored 언어, with the system's
    /// languages read once and handed to the window for its note.
    #[test]
    fn the_window_opens_in_the_stored_language() {
        let compact = compact_outside_tests(include_str!("main.rs"));
        assert_main_test_module_unread(&compact);
        let start = compact.find("fnopen_window(").unwrap();
        let end = start + compact[start..].find("fnfallback_theme_for(").unwrap();
        let body = &compact[start..end];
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
    /// `open_window` binds `camera` once by a plain `let` (a second
    /// `let camera = …` or `let camera: … = …` would shadow the stored
    /// choice), never as `let mut camera`, and never as the first element
    /// of a tuple pattern, nor as the last of one that has no type
    /// annotation. Not caught here: a tuple's middle element, the last
    /// element of a tuple pattern with a type annotation, a `mut` inside a
    /// tuple, a destructuring
    /// (`let P { camera, .. } = …`), a pattern binding (`if let
    /// Some(camera)`, `match`, `for camera in`) and a closure argument
    /// `|camera|`.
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
            let own = open_windows_body(&file);
            let bindings = own.matches("letcamera=").count() + own.matches("letcamera:").count();
            assert_eq!(bindings, 1, "{ending:?}: open_window is: {own}");
            for other in ["letmutcamera", "let(camera", ",camera)="] {
                assert!(!own.contains(other), "{ending:?}: `{other}` in: {own}");
            }
            let window = with_ending(include_str!("window/app.rs"), ending);
            let run = run_of(&window);
            let whole = run.contains("keeper_and_saved(") && run.contains("Box::new(app)");
            assert!(whole, "{ending:?}: not run's whole body: {run}");
            // A slice that missed run's closing line runs on to the end of
            // the file. `run` is about a hundred lines long; the bound only
            // shows that the slice did not run on into the rest of the file.
            let count = run.lines().count();
            assert!(count < 150, "{ending:?}: {count} lines, not run's alone");
            assert!(!run.contains("load_camera"), "run reads the file: {run}");
        }
    }

    /// The window is given the lock it releases and retakes when Garim
    /// restarts itself, in its parts, through the restart seam; the marker
    /// and the event-loop hook are read inside `open_window`, after the
    /// lock step. Nothing else in the build would notice a lock bound and
    /// dropped instead.
    #[test]
    fn the_window_is_given_the_lock_through_the_restart_seam() {
        for ending in ["\n", "\r\n"] {
            let main = with_ending(include_str!("main.rs"), ending);
            let file = compact_outside_tests(&main);
            let start = file.find("fnopen_window(").unwrap();
            let body = &file[start..];
            for expected in [
                "lock:garim_app::instance::SharedLock,",
                "letmarker=garim_app::platform::restart_marker();",
                "restart:garim_app::window::RestartSeam::of(lock,marker,log.clone()),",
                "event_loop_hook:garim_app::platform::event_loop_hook(marker),",
            ] {
                assert_eq!(body.matches(expected).count(), 1, "{ending:?}: {body}");
            }
            let read = body.find("letmarker=").unwrap();
            let given = body
                .find("restart:garim_app::window::RestartSeam::of(")
                .unwrap();
            assert!(read < given, "{ending:?}");
            assert_eq!(file.matches("restart_marker()").count(), 1, "{ending:?}");
            assert_eq!(file.matches("event_loop_hook(").count(), 1, "{ending:?}");
        }
    }

    /// A Garim started by one that restarted itself says so in one INFO
    /// line, with whether it was asked to take the front, right after
    /// `open_window` reads the marker (after the lock step), and nowhere
    /// else.
    #[test]
    fn a_restarted_garim_says_so_once_after_reading_the_marker() {
        for ending in ["\n", "\r\n"] {
            let main = with_ending(include_str!("main.rs"), ending);
            let file = compact_outside_tests(&main);
            let line = concat!(
                "ifmarker.successor{tracing::info!(front=marker.activate,",
                "\"startedbyaGarimthatrestarteditself\");}"
            );
            assert_eq!(file.matches(line).count(), 1, "{ending:?}");
            assert_eq!(file.matches("restarteditself\"").count(), 1, "{ending:?}");
            let start = file.find("fnopen_window(").unwrap();
            let body = &file[start..];
            let read = body.find("letmarker=garim_app::platform::restart_marker();");
            let said = body.find(line);
            assert!(
                read.is_some() && said.is_some() && read < said,
                "{ending:?}"
            );
        }
    }

    /// Whether a start shows its window needs the tray's presence, which
    /// only the window's creator knows, so `open_window` hands the window
    /// the marker's two facts as they are, once each, and decides nothing
    /// itself (ADR-0029). No field of the window's parts says the answer.
    #[test]
    fn the_product_passes_the_markers_two_facts_and_decides_nothing() {
        // The removed field as a field or a read of one; a test's name may
        // still say what it tests.
        let removed = [concat!("starts", "_unseen:"), concat!(".starts", "_unseen")];
        for ending in ["\n", "\r\n"] {
            let main = with_ending(include_str!("main.rs"), ending);
            let file = compact_outside_tests(&main);
            let start = file.find("fnopen_window(").unwrap();
            let body = &file[start..];
            for pinned in [
                "silent_successor:marker.silent,",
                "update_start:marker.update_start,",
            ] {
                assert_eq!(body.matches(pinned).count(), 1, "{ending:?}: {pinned}");
                assert_eq!(file.matches(pinned).count(), 1, "{ending:?}: {pinned}");
            }
            for text in [
                main.as_str(),
                include_str!("window/app.rs"),
                include_str!("window/app/tests.rs"),
                include_str!("../examples/fake_video.rs"),
            ] {
                let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
                for form in removed {
                    assert!(!compact.contains(form), "{ending:?}: {form}");
                }
            }
        }
    }

    /// An update's start says so in one INFO line with its kind (a
    /// fieldless enum), right after the successor's line, and nowhere else.
    #[test]
    fn an_update_word_is_logged_once_by_kind() {
        for ending in ["\n", "\r\n"] {
            let main = with_ending(include_str!("main.rs"), ending);
            let file = compact_outside_tests(&main);
            let line = concat!(
                "ifletSome(start)=marker.update_start{",
                "tracing::info!(start=?start,\"startedbyaninstall\");}"
            );
            assert_eq!(file.matches(line).count(), 1, "{ending:?}");
            assert_eq!(file.matches("byaninstall\"").count(), 1, "{ending:?}");
            let successor = file.find("\"startedbyaGarimthatrestarteditself\");}");
            let said = file.find(line);
            assert!(
                successor.is_some() && said.is_some() && successor < said,
                "{ending:?}"
            );
        }
    }

    /// `run` gives the app which update start this is and whether it is
    /// the successor of a silent start, before the first screen is
    /// entered, and leaves the readers' hold its constant bound (only tests
    /// assign another).
    #[test]
    fn run_gives_the_app_its_update_start_and_its_silent_successor() {
        for ending in ["\n", "\r\n"] {
            let window = with_ending(include_str!("window/app.rs"), ending);
            let run: String = run_of(&window)
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            let opened = run.find("app.open_on(");
            assert!(opened.is_some(), "{ending:?}: {run}");
            for line in [
                "app.update_start=parts.update_start;",
                "app.silent_successor=parts.silent_successor;",
            ] {
                assert_eq!(run.matches(line).count(), 1, "{ending:?}: {line}");
                assert!(run.find(line) < opened, "{ending:?}: {line}");
            }
            assert!(!run.contains("reader_hold_bound"), "{ending:?}: {run}");
        }
    }

    /// `open_window`'s body, compacted, from its signature to the next
    /// function.
    fn open_windows_body(file: &str) -> &str {
        let start = file.find("fnopen_window(").unwrap();
        let end = start + file[start..].find("fnfallback_theme_for(").unwrap();
        &file[start..end]
    }

    /// A start by a camera reader builds the source that reads the driver
    /// and camera access without asking; a window start the ordinary one.
    /// One statement, so the reader demand is still given once.
    #[test]
    fn a_camera_start_builds_its_source_for_a_camera_start() {
        for ending in ["\n", "\r\n"] {
            let file = compact_outside_tests(&with_ending(include_str!("main.rs"), ending));
            let body = open_windows_body(&file).replace(",)", ")");
            let expected = concat!(
                "letsource=ifmarker.camera{",
                "garim_app::source::RealSource::for_camera_start(paths,artwork)",
                "}else{garim_app::source::RealSource::new(paths,artwork)}"
            );
            assert_eq!(body.matches(expected).count(), 1, "{ending:?}: {body}");
            assert_eq!(file.matches("for_camera_start(").count(), 1, "{ending:?}");
        }
    }

    /// A start by a camera reader sweeps nothing at start: it hands the
    /// window an empty sweep and the function that sweeps, which the window
    /// calls when the user first opens it.
    #[test]
    fn a_camera_start_takes_no_sweep_at_start() {
        for ending in ["\n", "\r\n"] {
            let file = compact_outside_tests(&with_ending(include_str!("main.rs"), ending));
            let body = open_windows_body(&file);
            for expected in [
                concat!(
                    "letsweep=ifmarker.camera{garim_app::platform::SweepHandle::none()",
                    "}else{garim_app::platform::clear_update_leftovers()};"
                ),
                "clear_leftovers:garim_app::platform::clear_update_leftovers,",
                "camera_start:marker.camera,",
            ] {
                assert_eq!(body.matches(expected).count(), 1, "{ending:?}: {expected}");
                assert_eq!(file.matches(expected).count(), 1, "{ending:?}: {expected}");
            }
        }
    }

    /// The kind of start reaches the marker once, after the marker's own
    /// lines are logged and before anything reads it: the source, the
    /// sweep, the restart seam and the event loop's hook. No binding named
    /// `camera` is made beside the stored camera choice.
    #[test]
    fn the_camera_kind_reaches_the_marker_before_the_hook() {
        for ending in ["\n", "\r\n"] {
            let file = compact_outside_tests(&with_ending(include_str!("main.rs"), ending));
            let body = open_windows_body(&file);
            let shadow = concat!(
                "letmarker=garim_app::platform::RestartMarker{",
                "camera:matches!(kind,Kind::Camera),..marker};"
            );
            assert_eq!(body.matches(shadow).count(), 1, "{ending:?}: {body}");
            let at = |text: &str| body.find(text).unwrap_or_else(|| panic!("{text}: {body}"));
            let shadowed = at(shadow);
            assert!(at("letmarker=garim_app::platform::restart_marker();") < shadowed);
            assert!(at("\"startedbyaninstall\");}") < shadowed);
            for after in [
                "letsource=",
                "letsweep=",
                "restart:garim_app::window::RestartSeam::of(lock,marker,log.clone()),",
                "event_loop_hook:garim_app::platform::event_loop_hook(marker),",
            ] {
                assert!(shadowed < at(after), "{ending:?}: {after}");
            }
            assert!(!file.contains("letmutmarker"), "{ending:?}");
            assert_eq!(file.matches("letcamera=").count(), 1, "{ending:?}");
            let main = mains_body();
            for opener in [
                "|s,p,l,o|open_window(s,p,l,o,Kind::Window,&log)",
                "|s,l|open_window(s,None,l,None,Kind::Camera,&log)",
            ] {
                assert_eq!(main.matches(opener).count(), 1, "{opener}: {main}");
            }
        }
    }

    /// `main` gives the start the real system reads, written inside the
    /// call; `start.rs` names neither outside its comments and tests.
    #[test]
    fn main_passes_the_two_real_camera_reads() {
        let main = mains_body();
        for read in [
            "garim_vcam::take_launch_event(LAUNCH_EVENT_BOUND)",
            "garim_vcam::console_session",
        ] {
            assert_eq!(main.matches(read).count(), 1, "{read}: {main}");
        }
        let start = compact_outside_tests(include_str!("start.rs"));
        for read in [
            "garim_vcam::take_launch_event(",
            "garim_vcam::console_session",
        ] {
            assert_eq!(start.matches(read).count(), 0, "{read} in start.rs");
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
        // No closing parenthesis: rustfmt wraps the signature and adds a
        // trailing comma.
        let start = file.find("fntake_instance_lock(start:Start").unwrap();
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
    }

    /// The lock step, read by lines with either line ending: first the
    /// refusal of a process that may not feed (ADR-0021, "Who may feed":
    /// such a process never opens the show-window event), then, for a
    /// window start only, the ask to a running Garim, then the acquire. A
    /// start by a camera reader never asks (ADR-0010), and nothing else
    /// outside tests asks.
    #[test]
    fn the_lock_step_checks_may_feed_then_asks_then_acquires() {
        for ending in ["\n", "\r\n"] {
            let text = include_str!("main.rs")
                .replace("\r\n", "\n")
                .replace('\n', ending);
            let product: Vec<&str> = text
                .lines()
                .take_while(|line| line.trim() != "#[cfg(test)]")
                .collect();
            let Some(start) = product
                .iter()
                .position(|l| l.starts_with("fn take_instance_lock("))
            else {
                panic!("main.rs has no line starting with `fn take_instance_lock(`");
            };
            let Some(length) = product[start..].iter().position(|l| l.starts_with('}')) else {
                panic!("`take_instance_lock` has no closing brace at column 0");
            };
            let body: Vec<&str> = product[start..start + length]
                .iter()
                .map(|line| line.trim())
                .collect();
            let at = |step: &str| {
                let found = body.iter().position(|line| line.starts_with(step));
                found.unwrap_or_else(|| panic!("no `{step}` in {body:#?}"))
            };
            let feed = at("if !garim_vcam::may_feed() {");
            let window = at("if start == Start::Window {");
            let ask = at("garim_app::platform::ask_running_instance_to_show();");
            let acquire = at("instance::acquire(");
            assert!(feed < window, "{body:#?}");
            assert_eq!(ask, window + 1, "{body:#?}");
            assert_eq!(body[ask + 1], "}", "{body:#?}");
            assert!(ask + 1 < acquire, "{body:#?}");
            let asks = product
                .iter()
                .filter(|line| !line.trim_start().starts_with("//"))
                .filter(|line| line.contains("ask_running_instance_to_show"))
                .count();
            assert_eq!(asks, 1, "the ask outside `take_instance_lock`");
        }
    }

    /// Why nothing new may come before the lock step.
    const BEFORE_THE_LOCK: &str = "nothing before the one-instance lock step may touch AppKit or \
        Launch Services: macOS counts a started Garim as launched only at a step after the lock \
        step, and a Garim that restarts itself tells a living successor by the lock being held";

    /// The non-comment lines of main.rs outside tests, trimmed, from the
    /// line that starts with `first` up to (not including) the first line
    /// after it that contains `end`; LF-normalised, read by lines.
    fn lines_before(first: &str, end: &str) -> Vec<String> {
        let text = include_str!("main.rs").replace("\r\n", "\n");
        let product: Vec<&str> = text
            .lines()
            .take_while(|line| line.trim() != "#[cfg(test)]")
            .collect();
        let Some(start) = product.iter().position(|l| l.starts_with(first)) else {
            panic!("main.rs has no line starting with `{first}`");
        };
        let Some(length) = product[start + 1..].iter().position(|l| l.contains(end)) else {
            panic!("no `{end}` after `{first}`");
        };
        product[start..=start + length]
            .iter()
            .map(|line| line.trim())
            .filter(|line| !line.is_empty() && !line.starts_with("//"))
            .map(str::to_owned)
            .collect()
    }

    /// Every line in `lines` is one of `allowed`.
    fn assert_only(lines: &[String], allowed: &[&str], place: &str) {
        for line in lines {
            assert!(
                allowed.contains(&line.as_str()),
                "`{line}` in {place}: {BEFORE_THE_LOCK}"
            );
        }
    }

    /// `main` up to its call of `start::run` (inside which the lock step
    /// is taken) holds only the statements it holds today. The look for a
    /// capture start stands before the lock step because a process started
    /// as the capture process must never take the instance lock, open a
    /// window or read settings.
    #[test]
    fn main_does_only_its_known_steps_before_the_lock_step() {
        let lines = lines_before("fn main()", "garim_app::start::run(");
        let allowed = [
            "fn main() -> ExitCode {",
            "unsafe {",
            "std::env::set_var(\"ORT_DISABLE_TELEMETRY\", \"1\");",
            "std::env::set_var(\"ORT_RUNNING_UNIT_TESTS\", \"1\");",
            "}",
            "let hardened = garim_app::harden::harden();",
            "let mut arguments = std::env::args_os().skip(1);",
            "let first = arguments.next();",
            "if let Some(token) =",
            "garim_capture::capture_process::requested(first.as_deref(), arguments.next().is_some())",
            "let hardened = garim_app::harden::complete_for_capture(hardened);",
            "garim_capture::capture_process::enter(token, hardened.for_capture());",
            "if garim_app::start::parse(std::env::args_os().skip(1), false)",
            "!= Ok(garim_app::start::Mode::ByCamera)",
            "{",
            "garim_app::platform::attach_parent_console();",
            "let failed_steps = hardened",
            ".steps()",
            ".filter(|(_, outcome)| matches!(outcome, garim_app::harden::Outcome::Failed(_)))",
            ".count();",
            "let log = match garim_app::platform::SYSTEM {",
            "garim_app::platform::System::Windows => {",
            "garim_app::log_file::LogSlot::new(garim_app::log_file::directory(), failed_steps)",
            "_ => garim_app::log_file::LogSlot::off(),",
            "};",
            "garim_app::start::logging(log.clone());",
            "garim_app::start::report(&hardened);",
            "let environment = garim_app::platform::settle_start_environment();",
        ];
        assert_only(&lines, &allowed, "`main` before the lock step");
    }

    /// The log slot and the Version screen's folder row take the folder
    /// from one function, and the opener asks the shell only through the
    /// directory check, so the folder opened is the folder written.
    #[test]
    fn the_log_folder_written_and_opened_comes_from_one_function() {
        for ending in ["\n", "\r\n"] {
            let main = compact_outside_tests(&with_ending(include_str!("main.rs"), ending));
            assert_eq!(
                main.matches("LogSlot::new(garim_app::log_file::directory(),")
                    .count(),
                1,
                "main.rs"
            );
            let opener =
                compact_outside_tests(&with_ending(include_str!("platform/windows.rs"), ending));
            assert_eq!(
                opener
                    .matches("super::folder_to_open(crate::log_file::directory())")
                    .count(),
                1,
                "platform/windows.rs"
            );
        }
    }

    /// `take_instance_lock` up to `instance::acquire(` holds only the
    /// feed check, the ask of a window start, and the settings path.
    #[test]
    fn the_lock_step_does_only_its_known_steps_before_the_lock() {
        let lines = lines_before("fn take_instance_lock(", "instance::acquire(");
        let allowed = [
            "fn take_instance_lock(",
            "start: Start,",
            ") -> Result<garim_app::instance::InstanceLock, garim_app::instance::Refusal> {",
            "if !garim_vcam::may_feed() {",
            "return Err(garim_app::instance::Refusal::BelowMedium);",
            "}",
            "if start == Start::Window {",
            "garim_app::platform::ask_running_instance_to_show();",
            "use garim_app::instance;",
            "let settings = garim_app::settings::default_path();",
            "let dir = settings.as_deref().and_then(std::path::Path::parent);",
        ];
        assert_only(&lines, &allowed, "`take_instance_lock` before the lock");
    }

    /// eframe's winit and the direct lines `garim-app` names for its macOS
    /// event-loop option and its Windows call on the window must stay one
    /// crate: two would give the option to an event loop eframe never
    /// builds, and the call to a window type eframe never makes.
    #[test]
    fn the_lock_holds_one_winit() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock");
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("\r\n", "\n");
        let entries = text
            .lines()
            .filter(|line| *line == "name = \"winit\"")
            .count();
        assert_eq!(
            entries, 1,
            "Cargo.lock must hold exactly one winit: eframe's and garim-app's direct lines (the macOS event-loop option, the Windows call on the window) must stay one crate"
        );
    }

    /// `platform::clear_undecorated_shadow` rests on what these two versions
    /// do (where egui-winit sets the undecorated shadow, whether eframe
    /// makes the root window anew without calling the creator, how winit's
    /// handler moves the client area); a new version is read again before
    /// it is taken.
    #[test]
    fn the_lock_holds_the_versions_the_window_was_read_against() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock");
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        let pinned = [
            (
                "name = \"egui-winit\"",
                "version = \"0.37.0\"",
                "egui-winit changed: read again where it sets winit's undecorated shadow (create_winit_window_attributes and the Decorations command) and whether eframe makes the root window anew without calling the creator, then update this version; see platform::clear_undecorated_shadow",
            ),
            (
                "name = \"winit\"",
                "version = \"0.30.13\"",
                "winit changed: read its Windows WM_NCCALCSIZE handler again (the undecorated shadow's one-pixel move), then update this version; see platform::clear_undecorated_shadow",
            ),
        ];
        for (name, version, message) in pinned {
            let at: Vec<usize> = (0..lines.len()).filter(|&i| lines[i] == name).collect();
            assert_eq!(at.len(), 1, "{message}");
            assert_eq!(lines.get(at[0] + 1), Some(&version), "{message}");
        }
    }

    /// `source`'s product code with every whitespace character removed:
    /// comments are gone and each item marked exactly `#[cfg(test)]` is
    /// gone wherever it stands (the repository's scanner); what the scanner
    /// cannot measure stays and is read as product code. That makes a guard
    /// that forbids a call stricter; for a guard that requires one, a test
    /// item the scanner could not measure could supply the needle, which the
    /// sentinels (in [`mains_body`] and its kin: a name only the test module
    /// holds must be absent) refuse. A string literal
    /// keeps its text less its whitespace, the form the needles of the
    /// guards are written in ([`product_text`] keeps it whole). The result
    /// holds no `#[cfg(test)]` outside string literals.
    fn compact_outside_tests(source: &str) -> String {
        let product = text(&without_test_items(&lex(source)));
        product.chars().filter(|c| !c.is_whitespace()).collect()
    }

    /// A test item in the middle of a file does not end its product text,
    /// and the text loses its whitespace also inside a literal.
    #[test]
    fn compact_outside_tests_reads_past_a_test_item() {
        let source =
            "fn a() {}\n#[cfg(test)]\nfn t() { hidden(); }\nfn late() { wanted(\"a  b\"); }";
        let text = compact_outside_tests(source);
        assert!(text.contains("fna(){}"), "{text}");
        assert!(text.contains("wanted(\"ab\");"), "{text}");
        assert!(!text.contains("hidden"), "{text}");
        assert!(!text.contains("#[cfg(test)]"), "{text}");
    }

    /// A literal holding `//` or the test marker is text, not a comment or
    /// the start of test code.
    #[test]
    fn compact_outside_tests_keeps_a_string_holding_a_comment_marker() {
        let source = "let u = \"https://x//y\"; after();\nlet m = \"#[cfg(test)]\"; later();";
        let text = compact_outside_tests(source);
        assert!(text.contains("\"https://x//y\""), "{text}");
        assert!(text.contains("after();"), "{text}");
        assert!(text.contains("later();"), "{text}");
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
            "tracing::error!(kind=failed.error_kind(),opened=failed.opened,",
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
    }

    /// The check at start is begun in `open_window`, once, with the holder
    /// of the update handle the window is given, before the window's parts
    /// are built. The names are assembled with `concat!` so this test's own
    /// text names neither the handle nor the seam's constructor (the
    /// updater's tests require that of `main.rs`'s tests).
    #[test]
    fn the_check_at_start_is_begun_with_the_update_handles_holder() {
        for ending in ["\n", "\r\n"] {
            let file = compact_outside_tests(&with_ending(include_str!("main.rs"), ending));
            let start = file.find("fnopen_window(").unwrap();
            let end = start + file[start..].find("fnfallback_theme_for(").unwrap();
            let body = &file[start..end];
            let place = body.find(concat!(
                "letin_place=garim_app::platform::installed_place(",
                "garim_app::platform::SYSTEM)==Some(true);"
            ));
            let bound = body.find(concat!(
                "letupdates=garim_app::updater::Update",
                "Handle::new(garim_app::platform::auto_update(garim_app::platform::SYSTEM),",
                "garim_app::platform::manifest_target(garim_app::platform::SYSTEM,",
                "garim_app::platform::ARCH,),",
                "garim_app::platform::unasked_by(garim_app::platform::SYSTEM,",
                "in_place,!cfg!(debug_assertions),),);"
            ));
            let started = body.find("garim_app::platform::start_self_check(updates.self_check());");
            let parts = body.find("letparts=garim_app::window::Parts{");
            let seam = body.find(concat!(
                "updates:garim_app::window::UpdateSeam",
                "::of(updates),"
            ));
            // The window is handed the same value (`Parts::in_place`).
            let handed = parts.and_then(|at| body[at..].find("in_place,"));
            let ordered = place.is_some()
                && place < bound
                && bound < started
                && started < parts
                && parts < seam
                && handed.is_some();
            assert!(ordered, "{ending:?}: {body}");
            assert_eq!(file.matches("start_self_check(").count(), 1, "{file}");
            assert_eq!(file.matches("installed_place(").count(), 1, "{file}");
        }
    }

    /// Whether `main`, compacted, calls the sweep of the update directory
    /// once, in `open_window`, after the marker is read (so after the lock
    /// step) and before the window runs, and hands the window the function
    /// once (for a start by a camera reader, which sweeps when its window
    /// is first opened).
    fn clears_leftovers_in_order(file: &str) -> bool {
        let call = concat!("}else{garim_app::platform::clear_update_", "leftovers()};");
        let handed = concat!(
            "clear_leftovers:garim_app::platform::clear_update_",
            "leftovers,"
        );
        let Some(start) = file.find("fnopen_window(") else {
            return false;
        };
        let Some(end) = file[start..].find("fnfallback_theme_for(") else {
            return false;
        };
        let body = &file[start..start + end];
        let read = body.find("letmarker=garim_app::platform::restart_marker();");
        let cleared = body.find(call);
        let run = body.find("garim_app::window::run(settled,parts)");
        let once = file.matches(concat!("clear_update_", "leftovers(")).count() == 1
            && file.matches(call).count() == 1
            && file.matches(handed).count() == 1;
        once && read.is_some() && read < cleared && cleared < run
    }

    /// A window start sweeps the update directory after the lock step
    /// (`open_window` is reached only with the lock taken) and before the
    /// window; a start by a camera reader sweeps when its window is first
    /// opened. A copy with the call moved before the marker is read is
    /// refused.
    #[test]
    fn the_leftovers_are_cleared_in_the_window_start_after_the_marker_and_before_the_window() {
        let call = concat!("}else{garim_app::platform::clear_update_", "leftovers()};");
        let read = "letmarker=garim_app::platform::restart_marker();";
        for ending in ["\n", "\r\n"] {
            let file = compact_outside_tests(&with_ending(include_str!("main.rs"), ending));
            assert!(clears_leftovers_in_order(&file), "{ending:?}: {file}");
            let planted = file
                .replacen(call, "", 1)
                .replacen(read, &format!("{call}{read}"), 1);
            assert!(!clears_leftovers_in_order(&planted), "{ending:?}");
        }
    }

    /// The kinds a test can build (as `only_a_drawing_surface_never_made_is_told`
    /// in `window/app/tests.rs`: eframe re-exports neither glutin nor winit);
    /// the other four rest on `error_kind` naming every variant with no `_`.
    /// The text given to each error is not in its kind.
    #[test]
    fn the_windows_failure_is_logged_by_its_kind() {
        let painter = eframe::egui_glow::PainterError::from(String::from("/Users/someone/gl"));
        let kinds = [
            (
                eframe::Error::AppCreation("/Users/someone".into()),
                "app-creation",
            ),
            (eframe::Error::OpenGL(painter), "opengl"),
        ];
        for (error, expected) in kinds {
            let failed = garim_app::window::Failed {
                error,
                opened: false,
            };
            let kind = failed.error_kind();
            assert_eq!(kind, expected);
            assert!(!kind.contains(['/', '\\']), "{kind}");
        }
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

    /// Every `.rs` file under the app's `src` and then under
    /// `garim-vision`'s, `garim-capture`'s, `garim-vcam`'s, `garim-core`'s
    /// and `garim-render`'s, that is not a
    /// whole test file (`tests.rs`, anything under a `tests` directory,
    /// `test_log.rs`) nor one of the Linux lane's ([`linux_lane`]), as its
    /// path from its `src` with `/` separators (the crate's name and `/`
    /// before another crate's) and its text. A walk of the directories, so
    /// a new file is seen without being listed.
    fn product_sources() -> Vec<(String, String)> {
        let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut files = sources_under(&manifest.join("src"), "");
        for name in [
            "garim-vision",
            "garim-capture",
            "garim-vcam",
            "garim-core",
            "garim-render",
        ] {
            let src = manifest.join(format!("../{name}/src"));
            // A missing crate would make the scan pass on nothing.
            assert!(src.is_dir(), "{name}'s sources are not at {src:?}");
            files.extend(sources_under(&src, &format!("{name}/")));
        }
        files.retain(|(shown, _)| !linux_lane(shown));
        files
    }

    /// Whether the shown name is one of the Linux lane's, which the scan does not read.
    fn linux_lane(shown: &str) -> bool {
        shown.starts_with("garim-capture/linux/")
            || shown.starts_with("garim-vcam/linux/")
            || shown == "garim-vcam/helper.rs"
    }

    #[test]
    fn the_linux_lanes_files_are_left_out_by_whole_path() {
        for shown in [
            "garim-vcam/helper.rs",
            "garim-vcam/linux/mod.rs",
            "garim-capture/linux/a/b.rs",
        ] {
            assert!(linux_lane(shown), "{shown}");
        }
        for shown in [
            "garim-vcam/macos/helper.rs",
            "garim-vcam/linux.rs",
            "linux/x.rs",
            "garim-capture/macos/mod.rs",
        ] {
            assert!(!linux_lane(shown), "{shown}");
        }
    }

    /// Every workspace crate named `garim-…` with a `src` directory is linked
    /// into the app, so its records reach the log file (`start::own`); the
    /// scan must read each one, and the app's own sources, or a crate added
    /// later would log unread.
    #[test]
    fn the_scan_reads_every_crate_whose_records_reach_the_log_file() {
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let files = product_sources();
        let mut missing = Vec::new();
        for entry in std::fs::read_dir(&crates).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if !name.starts_with("garim-") || name == "garim-app" || !path.join("src").is_dir() {
                continue;
            }
            let prefix = format!("{name}/");
            if !files.iter().any(|(shown, _)| shown.starts_with(&prefix)) {
                missing.push(name);
            }
        }
        missing.sort();
        assert!(missing.is_empty(), "not scanned: {missing:?}");
        assert!(files.iter().any(|(shown, _)| shown == "main.rs"));
    }

    /// `product_sources` for one `src` directory, each name after `prefix`.
    fn sources_under(src: &std::path::Path, prefix: &str) -> Vec<(String, String)> {
        let mut pending = vec![src.to_path_buf()];
        let mut files = Vec::new();
        while let Some(path) = pending.pop() {
            if path.is_dir() {
                pending.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
                continue;
            }
            let relative = path.strip_prefix(src).unwrap();
            let parts: Vec<String> = relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect();
            let name = parts.last().unwrap().as_str();
            let test_file = name == "tests.rs" || name == "test_log.rs";
            if name.ends_with(".rs") && !test_file && !parts.iter().any(|p| p == "tests") {
                let shown = format!("{prefix}{}", parts.join("/"));
                files.push((shown, std::fs::read_to_string(&path).unwrap()));
            }
        }
        files
    }

    /// Whether a word (an identifier or keyword) outside literals starts at
    /// `i`, read on the original spacing.
    fn is_word_start(code: &[(char, bool)], i: usize) -> bool {
        let (c, literal) = code[i];
        let joined = i > 0 && !code[i - 1].1 && is_identifier(code[i - 1].0);
        !literal && is_identifier(c) && !joined
    }

    /// The tracing macros whose calls are scanned: the events and the
    /// spans (a span's fields are logged as an event's are).
    const LOG_MACROS: [&str; 12] = [
        "trace",
        "debug",
        "info",
        "warn",
        "error",
        "event",
        "span",
        "trace_span",
        "debug_span",
        "info_span",
        "warn_span",
        "error_span",
    ];

    /// Every call of a `LOG_MACROS` name outside `#[cfg(test)]` items,
    /// qualified or bare, with `(`, `[` or `{`, from its opening delimiter
    /// to its balanced close, on the original spacing. The name must be a
    /// whole word (`my_warn!` is not taken; `return error!(` is). Panics,
    /// naming `path`, when a call does not end.
    fn log_calls(path: &str, source: &str) -> Vec<Code> {
        let code = without_test_items(&lex(source));
        let mut calls = Vec::new();
        let mut i = 0;
        while i < code.len() {
            if !is_word_start(&code, i) {
                i += 1;
                continue;
            }
            let (word, end) = word_at(&code, i);
            let bang = skip_whitespace(&code, end);
            let open = skip_whitespace(&code, bang + 1);
            let called = code.get(bang) == Some(&('!', false))
                && matches!(code.get(open), Some(('(' | '[' | '{', false)));
            if called && LOG_MACROS.contains(&word.as_str()) {
                let Some(close) = past_group(&code, open) else {
                    let start = code[..open].iter().rposition(|&(c, _)| c == '\n');
                    let line = text(&code[start.map_or(0, |n| n + 1)..]);
                    let line = line.lines().next().unwrap_or_default().trim();
                    panic!("a log call that does not end: {path}: {line}")
                };
                calls.push(code[open..close].to_vec());
                i = close;
            } else {
                i = end;
            }
        }
        calls
    }

    /// `code` without whitespace outside literals: the form the bans and
    /// the allowlist are written in.
    fn compact(code: &[(char, bool)]) -> Code {
        code.iter()
            .copied()
            .filter(|&(c, literal)| literal || !c.is_whitespace())
            .collect()
    }

    fn text(code: &[(char, bool)]) -> String {
        code.iter().map(|&(c, _)| c).collect()
    }

    /// Whether `word` stands as a whole word outside literals in `code`.
    fn has_word(code: &[(char, bool)], word: &str) -> bool {
        (0..code.len()).any(|i| is_word_start(code, i) && word_at(code, i).0 == word)
    }

    /// The call's arguments that show a value through `?` (outside a
    /// literal), whitespace-free.
    fn debug_arguments(call: &[(char, bool)]) -> Vec<String> {
        arguments(&compact(call))
            .iter()
            .filter(|argument| argument.iter().any(|&(c, literal)| c == '?' && !literal))
            .map(|argument| text(argument))
            .collect()
    }

    /// Lines that start, after indentation, with `tracing::` and a
    /// `LOG_MACROS` name and `!`, before the file's `mod tests {` line; read
    /// without the lexer, so a lexer thrown off anywhere finds fewer calls
    /// than this.
    fn plain_log_lines(source: &str) -> usize {
        source
            .replace("\r\n", "\n")
            .lines()
            .take_while(|line| !line.trim_end().ends_with("mod tests {"))
            .filter(|line| {
                let line = line.trim_start();
                LOG_MACROS
                    .iter()
                    .any(|name| line.starts_with(&format!("tracing::{name}!")))
            })
            .count()
    }

    /// The call's arguments, split at its commas at depth 0 outside
    /// literals.
    fn arguments(call: &[(char, bool)]) -> Vec<Code> {
        let inner = &call[1..call.len().saturating_sub(1).max(1)];
        let mut parts = vec![Code::new()];
        let mut depth = 0isize;
        for &(c, literal) in inner {
            match c {
                _ if literal => {}
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth -= 1,
                ',' if depth == 0 => {
                    parts.push(Code::new());
                    continue;
                }
                _ => {}
            }
            parts.last_mut().unwrap().push((c, literal));
        }
        parts
    }

    /// Fields whose value may be shown in a log line through `?` (Debug),
    /// in the walker's whitespace-free form, by file, with the number of
    /// arguments that match exactly (a new use, or an entry no longer used,
    /// fails). Each type was opened and holds only Garim's own fieldless or
    /// numeric types, or an I/O error's `ErrorKind` (fieldless, no path), or
    /// for another crate's lines, a numeric code type of a dependency, looked
    /// at again when that dependency is raised (`ort::ErrorCode`, fieldless
    /// at the pinned `ort` version; `windows_result::HRESULT`, whose `Debug`
    /// prints `HRESULT(0x…)`), or a byte array. A new entry is argued for in
    /// the same way: its type opened, its contents named here.
    const DEBUG_ALLOWED: &[Allowed] = &[
        // `io::ErrorKind`: fieldless.
        ("install.rs", "kind=?error.kind()", 1),
        ("pipeline/yunet.rs", "kind=?error.kind()", 1),
        // The settings' failed write, and the own picture's copy that could
        // not be removed.
        ("window/app.rs", "?kind", 2),
        // `updater::DownloadError`: fieldless but `Fetch(FailureKind)`, and
        // `FailureKind` is fieldless; never a path or an address.
        ("window/app.rs", "kind=?error", 1),
        // `own_cover::Refused` (fieldless) of a picked picture the window
        // refused itself, and the `io::ErrorKind` (fieldless) of a reading
        // thread that could not start and of a copy that could not be kept;
        // never the picked path.
        ("window/app/own.rs", "?kind", 3),
        // `own_cover::Refused`: fieldless, in `read`'s and `load`'s
        // refusals; never the file's path, name or size.
        ("own_cover.rs", "?kind", 2),
        // Four calls: `platform::Failure` (fieldless) once,
        // `Refusal::Unavailable`'s `io::ErrorKind` (fieldless) twice, and
        // the log file's `io::ErrorKind` (fieldless, no text and no path)
        // once, in `note_fill`.
        ("start.rs", "?kind", 4),
        // `harden::Step` (fieldless) in both calls.
        ("start.rs", "?step", 2),
        // `harden::Outcome`: `Done`, `Skipped` or `Failed(i32)`.
        ("start.rs", "?outcome", 1),
        // `StartEnvironment`: `Settled` (three `bool`s), `NoLocalDisplay`,
        // `Failed(Failure)` (fieldless).
        ("platform/mod.rs", "kind=?outcome", 1),
        // `platform::Failure`: fieldless.
        ("platform/mod.rs", "?kind", 1),
        // `Address`: fieldless; never the address's text.
        ("platform/mod.rs", "kind=?address", 1),
        // `io::ErrorKind` (fieldless) of the open panel's waiting thread
        // that could not start; never the picked path.
        ("platform/mod.rs", "kind=?err.kind()", 1),
        // `Option<bool>`: whether the update directory lies on the
        // installed bundle's volume; never a path.
        ("platform/mod.rs", "same_volume=?place.same_volume", 1),
        // `UpdateStart`: fieldless, the kind of an update's start.
        ("main.rs", "start=?start", 1),
        // `Answer`: fieldless.
        ("platform/linux.rs", "?answer", 1),
        // `Option<bool>` twice.
        ("platform/windows.rs", "took=?next.took", 1),
        ("platform/windows.rs", "held=?next.held", 1),
        // `Address` (fieldless) on the line for a log folder that is not
        // there; never the folder's path.
        ("platform/windows.rs", "kind=?address", 1),
        // `Raised` in both calls (output and inference threads): two
        // `RaiseStep`s (fieldless, or an `i32` code).
        ("pipeline/mod.rs", "?raised", 2),
        // `Raised` again, on the matte thread.
        ("pipeline/matte.rs", "?raised", 1),
        // `garim_core::StageError`: `Stage` (fieldless, or a fieldless
        // `CaptureErrorKind`) and `Recovery` (fieldless).
        ("keeper.rs", "?error", 1),
        ("pipeline/output.rs", "?error", 1),
        // `InferenceState`: fieldless, or a `StageError`.
        ("pipeline/status.rs", "inference=?after.inference", 1),
        // `BackgroundState`: fieldless.
        ("pipeline/status.rs", "background=?after.background", 1),
        // `Option<CaptureErrorKind>`: fieldless.
        ("pipeline/status.rs", "standing=?after.capture_standing", 1),
        // `Option<PolicyOutput>`: all `Copy`; `FaceLostSetting` is
        // fieldless.
        ("pipeline/status.rs", "published=?after.published", 1),
        // `Option<Fallback>`: fieldless, or a `StageError`.
        ("pipeline/status.rs", "fallback=?after.fallback", 1),
        // `Option<NeutralCause>`: fieldless.
        (
            "pipeline/status.rs",
            "neutral_cause=?after.neutral_cause",
            1,
        ),
        // `NeutralCounts`' `[u64; 10]`, on the "loop stopped" line.
        (
            "pipeline/status.rs",
            "neutral_causes=?after.neutral_causes.0",
            1,
        ),
        // `Option<StageError>` twice.
        ("pipeline/status.rs", "capture=?after.capture", 1),
        ("pipeline/status.rs", "output=?after.output", 1),
        // `Timing`'s `[u64; 3]` twice, in the "output changed" and the
        // "loop stopped" lines (the same fields both times).
        ("pipeline/status.rs", "gaps=?after.timing.gaps", 2),
        ("pipeline/status.rs", "late_ages=?after.timing.late_ages", 2),
        (
            "pipeline/status.rs",
            "matte_ages=?after.timing.matte_ages",
            1,
        ),
        (
            "pipeline/status.rs",
            "matte_runs_0=?after.timing.matte_runs[0]",
            1,
        ),
        (
            "pipeline/status.rs",
            "matte_runs_1=?after.timing.matte_runs[1]",
            1,
        ),
        // `InferenceError` (`garim-vision`'s `decode.rs`): fieldless.
        ("garim-vision/yunet.rs", "?reason", 1),
        ("garim-vision/landmarks.rs", "?reason", 1),
        // `ort::ErrorCode`: fieldless; a variant's name, never the
        // runtime's text.
        ("garim-vision/yunet.rs", "?code", 1),
        // The four-character code as `[u8; 4]`, as "camera started" logs it.
        (
            "garim-capture/macos/delegate.rs",
            "code=?code.to_be_bytes()",
            1,
        ),
        // `Option<isize>`: the underlying `NSError`'s code, a number; never its domain or
        // description.
        ("garim-capture/macos/mod.rs", "?underlying", 1),
        // `FrameSize` (two `u32`s) and the four-character code as `[u8; 4]`.
        ("garim-capture/macos/mod.rs", "chosen_size=?chosen.size", 1),
        ("garim-capture/macos/mod.rs", "chosen_code=?chosen.code", 1),
        // `Option<FrameSize>`, `Option<[u8; 4]>` and two `Option<f64>`, read back from the
        // running device.
        (
            "garim-capture/macos/mod.rs",
            "active_size=?active.map(|active|active.size)",
            1,
        ),
        (
            "garim-capture/macos/mod.rs",
            "active_code=?active.map(|active|active.code)",
            1,
        ),
        (
            "garim-capture/macos/mod.rs",
            "active_min_fps=?active.map(|active|active.min_fps)",
            1,
        ),
        (
            "garim-capture/macos/mod.rs",
            "active_max_fps=?active.map(|active|active.max_fps)",
            1,
        ),
        // `ReopenCause`: fieldless.
        ("garim-capture/macos/reopen.rs", "?cause", 4),
        // `garim_core::Stage`: fieldless, or `Capture` with a fieldless `CaptureErrorKind`.
        ("garim-capture/macos/reopen.rs", "error=?error.stage", 1),
        // `Option<isize>` twice: the error's code and its underlying error's; numbers only.
        ("garim-capture/macos/session.rs", "?code", 1),
        ("garim-capture/macos/session.rs", "?underlying", 1),
        // `ReopenCause`: fieldless.
        ("garim-capture/windows/owner.rs", "?cause", 3),
        // `garim_core::Stage`: fieldless, or `Capture` with a fieldless `CaptureErrorKind`.
        ("garim-capture/windows/owner.rs", "error=?error.stage", 1),
        // `windows_result::HRESULT`: a number; its `Debug` prints `HRESULT(0x8007000E)`. Never `?error`: that type carries the system's message.
        ("garim-capture/windows/owner.rs", "hr=?entered", 1),
        ("garim-capture/windows/owner.rs", "hr=?error.code()", 2),
        // `ReadFailure`: `Failed` (an `isize` code and a `bool`), `NotSubmitted` or `NoAnswer`.
        ("garim-vcam/macos/setup.rs", "?why", 1),
    ];

    /// One allowed form of a call: the shown file, the text, how often.
    type Allowed = (&'static str, &'static str, usize);

    /// Calls whose message is one `&'static str` passed whole (`"{}"`, `"{name}"`): the
    /// rule's `{` ban cannot see that the text is fixed, so each such call is listed with
    /// where its type is declared, and must occur exactly as often as it says. A listed
    /// call skips that one ban and no other check.
    const FIXED_TEXT_ALLOWED: &[Allowed] = &[
        // `Failed::what: &'static str` (`garim-vcam/src/macos/device.rs:63`), set from four
        // literals there.
        (
            "garim-vcam/macos/mod.rs",
            "(status=failed.status,\"{}\",failed.what)",
            1,
        ),
        (
            "garim-vcam/macos/reader_watch.rs",
            "(status=failed.status,\"{}\",failed.what)",
            1,
        ),
        // `text: &'static str` twice in `garim-vcam/src/macos/setup.rs`: the binding from
        // `activation_end_text` (`Option<&'static str>`, `:1771`) and `arm_check`'s
        // parameter (`:1678`).
        ("garim-vcam/macos/setup.rs", "(\"{text}\")", 2),
        // `late_end_text` returns `&'static str` (`garim-vcam/src/macos/setup.rs:1796`).
        (
            "garim-vcam/macos/setup.rs",
            "(\"{}\",late_end_text(event))",
            1,
        ),
    ];

    /// What is wrong with `call` (on its original spacing) in `file`, if
    /// anything, under the lists `debug` (`?` arguments) and `fixed` (whole
    /// calls that skip the `{` ban). Whether a count matches is the scan's.
    fn violations(
        file: &str,
        call: &[(char, bool)],
        debug: &[Allowed],
        fixed: &[Allowed],
    ) -> Vec<String> {
        let whole = text(&compact(call));
        let fixed_text = fixed
            .iter()
            .any(|&(f, allowed, _)| f == file && allowed == whole);
        let mut found = Vec::new();
        for banned in ["%", "{", "display(", "debug(", "to_string", "format!"] {
            if banned == "{" && fixed_text {
                continue;
            }
            if whole.contains(banned) {
                found.push(format!("{file}: `{banned}` in {whole}"));
            }
        }
        if has_word(call, "dyn") {
            found.push(format!("{file}: `dyn` in {whole}"));
        }
        for argument in arguments(&compact(call)) {
            let argument_text = text(&argument);
            for name in ["error", "err", "e", "source", "cause"] {
                let rest = argument_text.strip_prefix(name);
                let plain = rest.is_some_and(|r| {
                    r.is_empty()
                        || (r.starts_with('=') && !r.starts_with("=?") && !r.starts_with("=%"))
                });
                if plain {
                    found.push(format!("{file}: a plain field `{name}` in {whole}"));
                }
            }
        }
        for argument in debug_arguments(call) {
            let listed = debug
                .iter()
                .any(|&(f, allowed, _)| f == file && allowed == argument);
            if !listed {
                found.push(format!(
                    "{file}: `{argument}` is not allowlisted in {whole}"
                ));
            }
        }
        found
    }

    /// The places in a product source that reach tracing's `display`/`debug` helpers or
    /// name their types: a value wrapped outside a log call would pass the call's own bans.
    ///
    /// Read on the lexed text with its whitespace, by whole words, a path's `::` allowed
    /// spaces round it: the words `DisplayValue` and `DebugValue`; `field :: display` and
    /// `field :: debug` anywhere, in a `use` item too (the full paths through `tracing::`
    /// and `tracing_core::` as well, not `my_field::display`); and a `use` item that
    /// reaches `tracing`'s or `tracing_core`'s `field` module in one of the forms
    /// [`use_wraps_values`] names. A method call `.display()`, a type named `Display`, the
    /// `debug!` macro and the module's other items pass. The direct rule does not look at
    /// the crate: another module named `field` with a `display` or `debug` in it is
    /// refused too, loudly. Not caught: a renamed crate (`use tracing as t;`); an import in
    /// two steps through a name already imported (`use tracing::field;` and then `use
    /// field::{display};`, `use field::*;` or `use field as f;`: the `use` rule asks that
    /// the item itself name the crate); raw identifiers (`r#field`, `r#display`); and
    /// anything formatted into a local before the call (left to review, as plain fields
    /// are).
    fn wrapped_value_uses(code: &[(char, bool)]) -> Vec<String> {
        let tokens = path_tokens(code);
        let mut found = Vec::new();
        for (i, token) in tokens.iter().enumerate() {
            let at = |k: usize| tokens.get(i + k).map_or("", String::as_str);
            let helper = matches!(at(2), "display" | "debug");
            if token == "DisplayValue" || token == "DebugValue" {
                found.push(token.clone());
            } else if token == "field" && at(1) == "::" && helper {
                found.push(format!("field::{}", at(2)));
            } else if token == "use" {
                let end = tokens[i..]
                    .iter()
                    .position(|t| t == ";")
                    .map_or(tokens.len(), |n| i + n);
                if use_wraps_values(&tokens[i..end]) {
                    found.push(tokens[i..end].concat());
                }
            }
        }
        found
    }

    /// Whether the tokens of one `use` item, which names the crate `tracing` or
    /// `tracing_core`, reach a path segment `field` (after `::`, `{` or `,`) that is
    /// renamed (`field as f`), glob-imported (`field::*`), or opened as a group
    /// (`field::{…}`, read by depth to its closing brace) that holds `display`, `debug`,
    /// `*` or `self as`. The direct path `field::display` is left to the caller's own
    /// rule, so it is reported once; the same words elsewhere in the item (a `debug!`
    /// macro imported beside `field::Visit`) do not count, as they are not the helpers.
    fn use_wraps_values(item: &[String]) -> bool {
        let at = |k: usize| item.get(k).map_or("", String::as_str);
        let names_crate = (0..item.len())
            .any(|i| matches!(at(i), "tracing" | "tracing_core") && at(i + 1) == "::");
        let reaches_helpers = (1..item.len()).any(|i| {
            item[i] == "field"
                && matches!(at(i - 1), "::" | "{" | ",")
                && (at(i + 1) == "as"
                    || (at(i + 1) == "::" && at(i + 2) == "*")
                    || (at(i + 1) == "::"
                        && at(i + 2) == "{"
                        && group_wraps_values(&item[i + 2..])))
        });
        names_crate && reaches_helpers
    }

    /// Whether the brace group that opens at `group[0]` (up to its matching `}` by depth,
    /// or the item's end if it does not close) holds `display`, `debug` or `*`, or `self
    /// as` (the `field` module itself under another name), at any depth.
    fn group_wraps_values(group: &[String]) -> bool {
        let mut depth = 0usize;
        for (k, token) in group.iter().enumerate() {
            match token.as_str() {
                "{" => depth += 1,
                "}" => {
                    depth -= 1;
                    if depth == 0 {
                        return false;
                    }
                }
                "display" | "debug" | "*" => return true,
                "self" if group.get(k + 1).is_some_and(|t| t == "as") => return true,
                _ => {}
            }
        }
        false
    }

    /// `code`'s tokens outside whitespace: whole words (by `word_at`), `::` as one token,
    /// each other character alone, and one `"` for each run of literal characters, so no
    /// path is read across a literal.
    fn path_tokens(code: &[(char, bool)]) -> Vec<String> {
        let mut tokens = Vec::new();
        let mut i = 0;
        while i < code.len() {
            let (c, literal) = code[i];
            if literal {
                tokens.push(String::from("\""));
                i += code[i..].iter().take_while(|&&(_, l)| l).count();
            } else if c.is_whitespace() {
                i += 1;
            } else if is_identifier(c) {
                let (word, end) = word_at(code, i);
                tokens.push(word);
                i = end;
            } else if c == ':' && code.get(i + 1) == Some(&(':', false)) {
                tokens.push(String::from("::"));
                i += 2;
            } else {
                tokens.push(c.to_string());
                i += 1;
            }
        }
        tokens
    }

    /// What is wrong with how often each allowed form was used: every entry must be used
    /// exactly its count; an empty result is a pass.
    fn count_faults(
        used: &std::collections::BTreeMap<(String, String), usize>,
        allowed: &[Allowed],
    ) -> Vec<String> {
        let mut found = Vec::new();
        for &(file, argument, count) in allowed {
            let used = used
                .get(&(file.to_owned(), argument.to_owned()))
                .copied()
                .unwrap_or(0);
            if used != count {
                found.push(format!(
                    "{file}: `{argument}` is used {used} times, listed {count}"
                ));
            }
        }
        found
    }

    /// No log line of the app formats an error's text (`%`, an inline
    /// format argument, `display`, `dyn Error`) or a path: a line logs a
    /// kind Garim chose. Every `?` field is in `DEBUG_ALLOWED`, as often as
    /// it says; a plain field named like an error is refused (a `&dyn
    /// Error` passed plainly prints its whole source chain); no product
    /// source wraps a value in tracing's `display`/`debug` helpers outside a
    /// call ([`wrapped_value_uses`]).
    ///
    /// It reads the app's sources, `garim-vision`'s, `garim-core`'s,
    /// `garim-render`'s, and `garim-capture`'s
    /// and `garim-vcam`'s without the Linux lane's paths (both `linux/`
    /// directories and `garim-vcam/src/helper.rs`): their lines are shown in
    /// the app's log as its own are. The Linux lane's are left out for who
    /// owns them while that lane is paused; the first thing to settle there
    /// when it resumes is v4l2loopback's module version, logged through a
    /// value wrapped outside the call.
    ///
    /// Two lists: `DEBUG_ALLOWED` for `?` fields, and `FIXED_TEXT_ALLOWED`
    /// for calls whose message is one `&'static str` passed whole, which
    /// skip the `{` ban alone. Each entry must be used exactly its count.
    ///
    /// Not covered: other plain fields (left to review), `println!` and
    /// `eprintln!`, `#[instrument(err)]` and `#[instrument]`'s fields,
    /// `Span::record`, a macro of a crate's own that wraps a log call (none
    /// exists), and a renamed `tracing`. And the scan's own limit, in every
    /// crate it reads: only a measured item under the exact `#[cfg(test)]`
    /// is removed; anything else test-only is read as product code, so a
    /// test-only log line is judged like any other and can stand in, under
    /// an exact count, for a product line of the same text (the harm: an
    /// entry that outlives its line; any further use breaks the count).
    /// Inside a macro's braces a marked item-like token run up to a `;` is
    /// removed without a note (`scan/mod.rs`): `garim-core`'s convention
    /// test refuses a marked field, arm or statement in `garim-app/src` but
    /// not that macro shape (`m! { #[cfg(test)] const A, b; c }` is taken as
    /// a measured `const` item); no read source holds a log call in a macro
    /// body.
    #[test]
    fn no_log_line_in_the_app_formats_an_errors_text_or_a_path() {
        let mut found = Vec::new();
        let mut seen = std::collections::BTreeMap::new();
        let mut debug_uses = std::collections::BTreeMap::new();
        let mut fixed_uses = std::collections::BTreeMap::new();
        for (file, source) in product_sources() {
            let code = without_test_items(&lex(&source));
            for wrapped in wrapped_value_uses(&code) {
                found.push(format!("{file}: a value wrapped outside a call: {wrapped}"));
            }
            let calls = log_calls(&file, &source);
            // A lexer thrown off anywhere in the file finds fewer calls
            // than a plain reading of its lines.
            let plain = plain_log_lines(&source);
            assert!(calls.len() >= plain, "{file}: {} < {plain}", calls.len());
            seen.insert(file.clone(), calls.len());
            for call in calls {
                found.extend(violations(&file, &call, DEBUG_ALLOWED, FIXED_TEXT_ALLOWED));
                for argument in debug_arguments(&call) {
                    *debug_uses.entry((file.clone(), argument)).or_insert(0) += 1;
                }
                *fixed_uses
                    .entry((file.clone(), text(&compact(&call))))
                    .or_insert(0) += 1;
            }
        }
        // These files mark a `#[cfg(test)]` item before real log calls, or
        // are the vision crate's files that log; the first three of the
        // other crates' hold calls after a marked statement, the fourth
        // holds listed fixed-text calls, and the last is the render
        // crate's file that logs: a walk that missed them would pass on
        // nothing.
        for file in [
            "window/controls.rs",
            "platform/mod.rs",
            "i18n.rs",
            "garim-vision/yunet.rs",
            "garim-vision/landmarks.rs",
            "garim-capture/macos/reopen.rs",
            "garim-capture/windows/owner.rs",
            "garim-vcam/windows/watch.rs",
            "garim-vcam/macos/setup.rs",
            "garim-render/frame_cover.rs",
        ] {
            assert!(seen.get(file).is_some_and(|&n| n >= 1), "{file}: {seen:?}");
        }
        found.extend(count_faults(&debug_uses, DEBUG_ALLOWED));
        found.extend(count_faults(&fixed_uses, FIXED_TEXT_ALLOWED));
        assert!(found.is_empty(), "{}", found.join("\n"));
    }

    const SYNTHETIC: &str = concat!(
        "fn a() { tracing::info!(n = 1, \"a\"); }\n",
        "#[cfg(test)]\n",
        "#[path = \"x.rs\"]\n",
        "mod tests {\n",
        "    const S: &str = \"}\"; const R: &str = r#\"}\"#; const C: char = '}';\n",
        "    // } a comment\n",
        "    fn t() { tracing::info!(%hidden); }\n",
        "}\n",
        "fn b() { warn!(%seen, \"see https://example.org/)\"); }\n",
    );

    /// The calls `log_calls` finds in `source`, whitespace-free.
    fn call_texts(source: &str) -> Vec<String> {
        log_calls("made_up.rs", source)
            .iter()
            .map(|call| text(&compact(call)))
            .collect()
    }

    #[test]
    fn a_test_module_in_the_middle_hides_only_itself() {
        let calls = call_texts(SYNTHETIC);
        assert_eq!(calls.len(), 2, "{calls:?}");
        assert!(calls[1].starts_with("(%seen,"), "{calls:?}");
        assert!(
            !calls.iter().any(|call| call.contains("hidden")),
            "{calls:?}"
        );
    }

    #[test]
    fn a_brace_inside_a_literal_does_not_end_a_block() {
        let calls = call_texts(SYNTHETIC);
        // The `)` inside the message's address does not end the call.
        assert_eq!(
            calls[1], "(%seen,\"see https://example.org/)\")",
            "{calls:?}"
        );
    }

    #[test]
    fn a_crlf_source_reads_as_its_lf_form() {
        let crlf = SYNTHETIC.replace('\n', "\r\n");
        assert_eq!(
            log_calls("made_up.rs", &crlf),
            log_calls("made_up.rs", SYNTHETIC)
        );
        assert_eq!(log_calls("made_up.rs", SYNTHETIC).len(), 2);
    }

    #[test]
    fn each_banned_form_is_refused() {
        for call in [
            "tracing::error!(%error, \"m\");",
            "tracing::error!(\"m {error}\");",
            "tracing::error!(error = &error as &dyn std::error::Error, \"m\");",
            "tracing::error!(error = error, \"m\");",
            "tracing::error!(kind = ?error, \"m\");",
            "tracing::error!(kind = &e as &(dyn std::error::Error + 'static), \"m\");",
            "tracing::warn!(k = tracing::field::display(&x), \"m\");",
            "tracing::warn!(k = tracing::field::debug(&x), \"m\");",
            "tracing::warn!(k = x as &dyn Error, \"m\");",
            "tracing::warn!(k = x.to_string(), \"m\");",
            "tracing::warn!(k = format!(\"a\"), \"m\");",
            "tracing::warn!(err, \"m\");",
            "tracing::warn!(e = e, \"m\");",
            "tracing::warn!(source, \"m\");",
            "tracing::warn!(cause = c, \"m\");",
            "tracing::event!(Level::WARN, %x);",
        ] {
            let calls = log_calls("made_up.rs", call);
            assert_eq!(calls.len(), 1, "{call}");
            let found = violations("x.rs", &calls[0], DEBUG_ALLOWED, FIXED_TEXT_ALLOWED);
            assert!(!found.is_empty(), "{call}");
        }
        let fine = log_calls(
            "made_up.rs",
            "tracing::error!(kind = \"load\", dynamic = 1, \"a dyn\");",
        );
        assert_eq!(
            violations("x.rs", &fine[0], DEBUG_ALLOWED, FIXED_TEXT_ALLOWED),
            Vec::<String>::new()
        );
    }

    /// What the rule says of the one call in `source`, read as `file`, under
    /// the lists `debug` and `fixed`.
    fn judged(file: &str, source: &str, debug: &[Allowed], fixed: &[Allowed]) -> Vec<String> {
        let calls = log_calls("made_up.rs", source);
        assert_eq!(calls.len(), 1, "{source}");
        violations(file, &calls[0], debug, fixed)
    }

    #[test]
    fn a_listed_fixed_text_call_skips_only_the_brace_ban() {
        let fixed = [("x.rs", "(\"{}\",x.to_string())", 1)];
        assert_eq!(
            judged(
                "x.rs",
                "tracing::info!(\"{}\", x.to_string());",
                &[],
                &fixed
            ),
            ["x.rs: `to_string` in (\"{}\",x.to_string())"]
        );
        let fixed = [("x.rs", "(\"{}\",t)", 1)];
        let listed = "tracing::info!(\"{}\", t);";
        assert_eq!(judged("x.rs", listed, &[], &fixed), Vec::<String>::new());
        assert!(!judged("y.rs", listed, &[], &fixed).is_empty());
        for refused in [
            "tracing::info!(%e, \"{}\", t);",
            "tracing::info!(\"{}\", u);",
            "tracing::info!(\"m {error}\");",
        ] {
            assert!(
                !judged("x.rs", refused, &[], &fixed).is_empty(),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_debug_entry_matches_exactly() {
        let debug = [("x.rs", "hr=?error.code()", 1)];
        let listed = "tracing::warn!(hr = ?error.code(), \"m\");";
        assert_eq!(judged("x.rs", listed, &debug, &[]), Vec::<String>::new());
        let wider = "tracing::warn!(hr = ?error, \"m\");";
        assert!(!judged("x.rs", wider, &debug, &[]).is_empty());
        assert!(!judged("y.rs", listed, &debug, &[]).is_empty());
    }

    #[test]
    fn an_entry_must_be_used_exactly_its_count() {
        let used = |uses: &[(&str, &str, usize)]| {
            uses.iter()
                .map(|&(file, text, n)| ((file.to_owned(), text.to_owned()), n))
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let once = [("x.rs", "a", 1)];
        assert_eq!(
            count_faults(&used(&[("x.rs", "a", 1)]), &once),
            Vec::<String>::new()
        );
        assert!(!count_faults(&used(&[]), &once).is_empty());
        assert!(!count_faults(&used(&[("x.rs", "a", 2)]), &once).is_empty());
        let twice = [("x.rs", "b", 2)];
        assert!(!count_faults(&used(&[("x.rs", "b", 1)]), &twice).is_empty());
        // Uses in two files do not pool under one file's entry.
        let in_two = used(&[("x.rs", "a", 1), ("y.rs", "a", 1)]);
        assert!(!count_faults(&in_two, &[("x.rs", "a", 2)]).is_empty());
        let both = [("x.rs", "a", 1), ("y.rs", "a", 1)];
        assert_eq!(count_faults(&in_two, &both), Vec::<String>::new());
    }

    /// `wrapped_value_uses` on `source` as the real test reads it.
    fn wrapped_in(source: &str) -> Vec<String> {
        wrapped_value_uses(&without_test_items(&lex(source)))
    }

    #[test]
    fn a_wrapped_value_is_found_in_each_spelling() {
        for (source, hits) in [
            ("use tracing::field::DisplayValue;", 1),
            ("fn f() -> DebugValue<u8> {}", 1),
            ("let v = tracing::field::display(x);", 1),
            ("let v = tracing_core::field::debug(x);", 1),
            (
                "use tracing::field; fn f() { let v = field::display(x); }",
                1,
            ),
            ("use tracing::field::{display, Field};", 1),
            ("use tracing::field::*;", 1),
            ("use tracing::field as f;", 1),
            ("use tracing::{field as f, info};", 1),
            ("fn f() { return field::display(x); }", 1),
            ("let v = tracing :: field :: display(x);", 1),
            (
                "use tracing::{dispatcher::{self, Dispatch}, field::{Field, display}};",
                1,
            ),
            (
                "use tracing::{dispatcher::{self, Dispatch}, field as f};",
                1,
            ),
            ("use tracing::field::{self as f};", 1),
            ("use tracing::field::{self, *};", 1),
        ] {
            let found = wrapped_in(source);
            assert_eq!(found.len(), hits, "{source}: {found:?}");
        }
    }

    #[test]
    fn other_uses_of_those_words_pass() {
        for source in [
            "let v = my_field::display(x);",
            "let s = path.display();",
            "enum Display { A }",
            "use tracing::field::{Field, Visit};",
            "tracing::field::FieldSet::new(a, b)",
            "let s = \"tracing::field::display(\";",
            "use tracing::{debug, field::Visit};",
            "use tracing::{field::Field, info as i};",
            "use tracing::field::{self, Field};",
        ] {
            assert_eq!(wrapped_in(source), Vec::<String>::new(), "{source}");
        }
    }

    #[test]
    fn a_crlf_source_is_read_as_its_lf_form_by_the_wrapped_value_check() {
        let lf = "use tracing::field\n    ::*;\nfn f() {\n    let v = field::debug(x);\n}\n";
        let crlf = lf.replace('\n', "\r\n");
        assert_eq!(wrapped_in(lf).len(), 2, "{:?}", wrapped_in(lf));
        assert_eq!(wrapped_in(&crlf), wrapped_in(lf));
    }

    #[test]
    fn a_name_that_only_ends_like_a_log_macro_is_not_a_call() {
        assert_eq!(
            call_texts("my_warn!(%x); tracing::my_error!(%y);"),
            Vec::<String>::new()
        );
    }

    #[test]
    fn every_delimiter_span_and_a_call_after_a_keyword_are_found() {
        let source = "fn f() { return error!(a); }\nwarn!{b}; info_span![c]; tracing::span!(d);";
        assert_eq!(call_texts(source), ["(a)", "{b}", "[c]", "(d)"]);
    }

    #[test]
    fn a_marked_module_declaration_is_removed_to_its_semicolon() {
        let source = "#[cfg(test)]\nmod x;\nfn a() { tracing::info!(after); }";
        assert_eq!(call_texts(source), ["(after)"]);
    }

    #[test]
    fn a_marked_const_fn_and_impl_are_removed_whole() {
        let source = concat!(
            "#[cfg(test)]\npub(crate) const fn f() -> u8 { tracing::info!(one); 1 }\n",
            "#[cfg(test)]\nimpl X { fn g() { tracing::info!(two); } }\n",
            "fn b() { tracing::info!(kept); }",
        );
        assert_eq!(call_texts(source), ["(kept)"]);
    }

    /// The log calls of `source` and how many of them the rule refuses.
    fn calls_and_refused(source: &str) -> (Vec<String>, usize) {
        let refused = log_calls("made_up.rs", source)
            .iter()
            .filter(|call| {
                !violations("made_up.rs", call, DEBUG_ALLOWED, FIXED_TEXT_ALLOWED).is_empty()
            })
            .count();
        (call_texts(source), refused)
    }

    #[test]
    fn a_marked_union_hides_no_call_after_it() {
        let source = "#[cfg(test)]\nunion S;\nfn a() { tracing::info!(%x); }";
        assert_eq!(calls_and_refused(source), (vec!["(%x)".to_owned()], 1));
    }

    /// The product function after every planted marked thing below.
    const KEPT: &str = "\nfn a() { tracing::info!(\"kept\"); }";

    #[test]
    fn a_marked_const_unsafe_fn_hides_no_log_call_after_it() {
        let source = format!("#[cfg(test)]\nconst unsafe fn f() {{}}{KEPT}");
        assert_eq!(call_texts(&source), ["(\"kept\")"]);
    }

    #[test]
    fn a_marked_const_async_fn_hides_no_log_call_after_it() {
        let source = format!("#[cfg(test)]\nconst async fn f() {{}}{KEPT}");
        assert_eq!(call_texts(&source), ["(\"kept\")"]);
    }

    #[test]
    fn a_marked_fn_without_an_end_hides_no_call_in_it() {
        let source = "#[cfg(test)]\nfn f() { tracing::info!(%x);";
        assert_eq!(calls_and_refused(source), (vec!["(%x)".to_owned()], 1));
    }

    #[test]
    fn a_marked_use_without_its_end_hides_no_call_after_it() {
        let source = "fn m() { #[cfg(test)]\nuse x::y }\nfn a() { tracing::info!(%x); }";
        assert_eq!(calls_and_refused(source), (vec!["(%x)".to_owned()], 1));
    }

    #[test]
    fn a_marked_const_generic_parameter_hides_no_call_in_the_body() {
        let source = "fn g<#[cfg(test)] const N: usize>() { tracing::info!(%x); }";
        assert_eq!(calls_and_refused(source), (vec!["(%x)".to_owned()], 1));
    }

    #[test]
    fn a_marked_const_generic_parameter_behind_another_attribute_hides_no_call_in_the_body() {
        let source = "fn g<#[allow(unused)] #[cfg(test)] const N: usize>() { tracing::info!(%x); }";
        assert_eq!(calls_and_refused(source), (vec!["(%x)".to_owned()], 1));
    }

    #[test]
    fn a_macro_body_with_a_metavariable_hides_no_call_after_it() {
        let source = concat!(
            "macro_rules! m { ($x:expr) => { #[cfg(test)]\nconst A: u8 = $x; }; }",
            "\nfn a() { tracing::info!(%x); }"
        );
        assert_eq!(calls_and_refused(source), (vec!["(%x)".to_owned()], 1));
    }

    #[test]
    fn a_marked_field_named_union_hides_no_call_after_the_struct() {
        let source = "struct S { #[cfg(test)]\nunion: u8 }\nfn a() { tracing::info!(%x); }";
        assert_eq!(calls_and_refused(source), (vec!["(%x)".to_owned()], 1));
    }

    #[test]
    fn a_marked_arm_hides_no_call_in_its_body() {
        let source = "fn f(x: u8) { match x { #[cfg(test)]\nunion => { tracing::info!(%x); } } }";
        assert_eq!(calls_and_refused(source), (vec!["(%x)".to_owned()], 1));
    }

    #[test]
    fn a_statement_under_not_test_is_judged() {
        let source = "fn a() { #[cfg(not(test))]\ntracing::info!(%x); }";
        assert_eq!(calls_and_refused(source), (vec!["(%x)".to_owned()], 1));
    }

    #[test]
    fn a_statement_under_any_test_is_judged() {
        let source = "fn a() { #[cfg(any(test, feature = \"fake\"))]\n{ tracing::info!(%x); } }";
        assert_eq!(calls_and_refused(source), (vec!["(%x)".to_owned()], 1));
    }

    #[test]
    #[should_panic(expected = "a log call that does not end: made_up.rs")]
    fn a_log_call_that_does_not_end_stops_the_scan() {
        call_texts("fn a() { tracing::info!(x");
    }

    /// A prefixed raw string read as a plain one would end at its inner
    /// quote and open a string that runs to the end, past the call.
    #[test]
    fn c_and_byte_raw_strings_are_literals() {
        for prefix in ["cr", "br", "r"] {
            let source = format!("fn f() {{ let _ = {prefix}#\"a\"b\"#; tracing::info!(n = 1); }}");
            assert_eq!(call_texts(&source), ["(n=1)"], "{prefix}");
        }
    }

    /// Each of these, read wrongly, would swallow the call after it.
    #[test]
    fn literals_lifetimes_and_nested_comments_leave_the_call_found() {
        let source = concat!(
            "fn f<'a>(s: &'a str) -> char {\n",
            "    let _ = r#\"a\"b(\"#; let _ = cr#\"a\"(\"#; let _ = c\"(\";\n",
            "    /* outer /* inner ( */ still ( */\n",
            "    '\"'\n",
            "}\n",
            "fn g() { tracing::info!(n = 1); }\n",
        );
        assert_eq!(call_texts(source), ["(n=1)"]);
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
    /// `examples` and `benches` other than a `tests.rs`, each as its product
    /// code with its test items removed wherever they stand
    /// (`compact_outside_tests`); in that text the
    /// method form occurs once and the path form (`Type::with_reader_demand(`)
    /// never, so no second call there can hard-code the value. The names
    /// are assembled with `concat!` so this test's own text does not count.
    #[test]
    fn the_source_is_given_the_systems_reader_demand() {
        let call = concat!(".with_reader", "_demand(");
        let path_call = concat!("::with_reader", "_demand(");
        let (mut count, mut path_count) = (0, 0);
        for (_, text) in compact_sources_outside_tests(&["src", "examples", "benches"]) {
            count += text.matches(call).count();
            path_count += text.matches(path_call).count();
        }
        assert_eq!(count, 1, "{call} outside tests");
        assert_eq!(path_count, 0, "{path_call} outside tests");
        let file = compact_outside_tests(include_str!("main.rs"));
        let start = file.find("fnopen_window(").unwrap();
        let end = start + file[start..].find("fnfallback_theme_for(").unwrap();
        let expected = concat!(
            "letsource=ifmarker.camera{",
            "garim_app::source::RealSource::for_camera_start(paths,artwork)",
            "}else{garim_app::source::RealSource::new(paths,artwork)}",
            ".with_reader",
            "_demand(garim_app::platform::reader_demand(garim_app::platform::SYSTEM));"
        );
        // rustfmt adds a trailing comma when it wraps the argument.
        let body = file[start..end].replace(",)", ")");
        assert!(body.contains(expected), "{body}");
        // Whether the background model is usable is asked of the same
        // paths before the source takes them, and handed to the window.
        for ending in ["\n", "\r\n"] {
            let file = compact_outside_tests(&with_ending(include_str!("main.rs"), ending));
            let start = file.find("fnopen_window(").unwrap();
            let end = start + file[start..].find("fnfallback_theme_for(").unwrap();
            let body = &file[start..end];
            let asked = "lethas_segmenter=garim_app::install::has_segmenter(paths.as_ref());";
            let asked = body.find(asked);
            let built = body.find("letsource=ifmarker.camera{");
            assert!(asked.is_some() && asked < built, "{ending:?}: {body}");
            // The settings are read before the artwork is decoded with the
            // stored picture and the own picture's copy from the settings'
            // directory, and the artwork before the source that is handed
            // it.
            let read = body.find("letuser=");
            let own_dir =
                body.find("letown_dir=save_path.as_deref().and_then(std::path::Path::parent);");
            let decoded = body
                .find("letartwork=garim_app::artwork::load_with(user.background_picture,own_dir);");
            assert!(read.is_some() && read < own_dir, "{ending:?}: {body}");
            assert!(own_dir.is_some() && own_dir < decoded, "{ending:?}: {body}");
            assert!(decoded.is_some() && decoded < built, "{ending:?}: {body}");
            // One warning when the own picture is chosen and none is held,
            // asked of the artwork just decoded.
            let warned = body.find(concat!(
                "ifmatches!(user.emoji,garim_render::EmojiChoice::Own(_))",
                "&&artwork.as_ref().is_ok_and(|artwork|artwork.own.current().is_none()){",
                "tracing::warn!(\"theownpictureischosenandnoneisheld;",
                "afoundfaceisblurred\");}"
            ));
            assert!(
                warned.is_some() && decoded < warned && warned < built,
                "{ending:?}: {body}"
            );
            // The window shares the artwork's pictures: taken after the
            // decode and before the artwork moves into the source.
            let shared = body.find(
                "letbackgrounds=artwork.as_ref().ok().map(|artwork|artwork.backgrounds.clone());",
            );
            assert!(
                shared.is_some() && decoded < shared && shared < built,
                "{ending:?}: {body}"
            );
            assert_eq!(
                body.matches("backgrounds,").count(),
                1,
                "{ending:?}: {body}"
            );
            // And the own picture's slot, so a pick lands where the covers
            // read: taken in the same place, handed beside the pictures.
            let own = body.find("letown=artwork.as_ref().ok().map(|artwork|artwork.own.clone());");
            assert!(
                own.is_some() && decoded < own && own < built,
                "{ending:?}: {body}"
            );
            assert_eq!(
                body.matches("backgrounds,own,").count(),
                1,
                "{ending:?}: {body}"
            );
            let handed = "whole_frame_picture:source.has_whole_frame_picture(),has_segmenter,";
            assert_eq!(body.matches(handed).count(), 1, "{ending:?}: {body}");
            // The product opens in the system's theme, and its install
            // state follows the checks: only the development example sets
            // these otherwise. `main` decides the first screen from one
            // fact alone, whether the installer's outcome is carried: 버전
            // with it, the main screen without it, and hands the outcome on.
            for pinned in [
                concat!(
                    "start:ifoutcome.is_some(){garim_app::window::StartScreen::Version",
                    "}else{garim_app::window::StartScreen::Main},"
                ),
                "outcome,",
                "forced_theme:None,",
                "own_refused:None,",
                "install_shown:None,",
            ] {
                let count = body.matches(pinned).count();
                assert_eq!(count, 1, "{ending:?}: {pinned}: {body}");
            }
            // The outcome is named three times: the parameter, the one
            // choice above and the hand-on; nothing else in `open_window`
            // reads it.
            assert_eq!(body.matches("outcome").count(), 3, "{ending:?}: {body}");
            // No other screen is chosen.
            assert_eq!(
                body.matches("StartScreen::").count(),
                2,
                "{ending:?}: {body}"
            );
        }
    }

    /// Every `.rs` file under the crate's directories `dirs` other than a
    /// `tests.rs`, as its path and its text through
    /// [`compact_outside_tests`] (its test items removed wherever they stand).
    fn compact_sources_outside_tests(dirs: &[&str]) -> Vec<(std::path::PathBuf, String)> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut pending: Vec<_> = dirs.iter().map(|dir| root.join(dir)).collect();
        let mut files = Vec::new();
        while let Some(path) = pending.pop() {
            if path.is_dir() {
                pending.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            } else if path.extension().is_some_and(|ext| ext == "rs") && !path.ends_with("tests.rs")
            {
                let text = compact_outside_tests(&std::fs::read_to_string(&path).unwrap());
                files.push((path, text));
            }
        }
        files
    }

    /// The source-text guards' walkers skip some files as test code, each
    /// by a rule of its own written inline (`sources_under`,
    /// [`compact_sources_outside_tests`], the library's
    /// `calls_outside_tests` and the updater's `product_files`). That every
    /// file so skipped under `src` is declared test-only is held, for every
    /// crate and by a wider name rule, by `garim-core`'s `repo_conventions`
    /// test `every_file_skipped_as_test_code_is_declared_test_only`. This
    /// test holds the rest, with its own copy of the walkers' union (a rule
    /// changed in a walker is not noticed here): a file named `tests.rs` or
    /// `test_log.rs`, or anything under a directory named `tests`. Every
    /// file so skipped under `examples` and `benches` is declared under
    /// `#[cfg(test)]` (for a file under a `tests` directory, that
    /// directory's module is), and no product `#[path = …]` in `src`
    /// (whitespace inside the brackets allowed) names a skipped file.
    #[test]
    fn skipped_files_outside_src_are_test_only_and_no_product_path_names_one() {
        let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let (mut wrong, mut checked) = (Vec::new(), Vec::new());
        for dir in ["examples", "benches"] {
            let root = crate_dir.join(dir);
            for relative in rs_files_under(&root, std::path::Path::new("")) {
                let Some(entry) = skipped_entry(&relative) else {
                    continue;
                };
                checked.push(format!("{dir}/{}", relative.display()).replace('\\', "/"));
                if !entry_declared_test_only(&root, &entry) {
                    wrong.push(format!("{dir}/{}: not declared test-only", entry.display()));
                }
            }
        }
        // A walk that found nothing would pass on nothing.
        let known = "examples/replay_measure/matte/tests.rs";
        assert!(checked.iter().any(|path| path == known), "{checked:?}");
        let src = crate_dir.join("src");
        for relative in rs_files_under(&src, std::path::Path::new("")) {
            if skipped_entry(&relative).is_none() {
                wrong.extend(product_paths_to_skipped(&src, &relative));
            }
        }
        wrong.sort();
        wrong.dedup();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Every `.rs` file under `root/relative`, as its path from `root`;
    /// none when it is not a directory.
    fn rs_files_under(
        root: &std::path::Path,
        relative: &std::path::Path,
    ) -> Vec<std::path::PathBuf> {
        let Ok(entries) = std::fs::read_dir(root.join(relative)) else {
            return Vec::new();
        };
        let mut files = Vec::new();
        for entry in entries {
            let path = relative.join(entry.unwrap().file_name());
            if root.join(&path).is_dir() {
                files.extend(rs_files_under(root, &path));
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
        files
    }

    /// For a file the walkers skip (the union above), the module entry
    /// whose declaration makes it test-only: the first `tests` directory on
    /// its way, else the file itself; `None` for a file no walker skips.
    fn skipped_entry(relative: &std::path::Path) -> Option<std::path::PathBuf> {
        let parts: Vec<_> = relative.components().collect();
        let mut entry = std::path::PathBuf::new();
        for (at, part) in parts.iter().enumerate() {
            entry.push(part);
            let name = part.as_os_str();
            let skipped = if at + 1 == parts.len() {
                name == "tests.rs" || name == "test_log.rs"
            } else {
                name == "tests"
            };
            if skipped {
                return Some(entry);
            }
        }
        None
    }

    /// Whether the module `entry` (a path from `root`) is declared only
    /// under `#[cfg(test)]` in its parent: `lib.rs` or `main.rs` at the
    /// root, else the directory's `mod.rs`, the file beside it, or the
    /// directory's `main.rs` (the crate root of an example or a bench made
    /// of a directory, `examples/<name>/main.rs`).
    fn entry_declared_test_only(root: &std::path::Path, entry: &std::path::Path) -> bool {
        let Some(name) = entry.file_stem().and_then(|stem| stem.to_str()) else {
            return false;
        };
        let dir = entry.parent().unwrap_or(std::path::Path::new(""));
        let parents = if dir.as_os_str().is_empty() {
            vec![root.join("lib.rs"), root.join("main.rs")]
        } else {
            vec![
                root.join(dir).join("mod.rs"),
                root.join(dir).with_extension("rs"),
                root.join(dir).join("main.rs"),
            ]
        };
        let declaring: Vec<String> = parents
            .iter()
            .filter_map(|parent| std::fs::read_to_string(parent).ok())
            .filter(|text| declares_module(&lex(text), name))
            .collect();
        !declaring.is_empty() && declaring.iter().all(|text| declared_test_only(text, name))
    }

    /// Whether `parent` declares the module `name` and only inside items
    /// marked `#[cfg(test)]`: `mod name` stands in its lexed text and not
    /// in its product code.
    fn declared_test_only(parent: &str, name: &str) -> bool {
        let code = lex(parent);
        declares_module(&code, name) && !declares_module(&without_test_items(&code), name)
    }

    /// Whether `mod name` stands in `code` as two words outside literals,
    /// whatever whitespace is between them.
    fn declares_module(code: &[(char, bool)], name: &str) -> bool {
        (0..code.len())
            .filter(|&i| is_word_start(code, i))
            .any(|i| {
                let (word, end) = word_at(code, i);
                word == "mod" && word_at(code, end).0 == name
            })
    }

    /// For each product `#[path = "…"]` of the `src` file `relative` that
    /// names a file the walkers skip, a line saying so.
    fn product_paths_to_skipped(root: &std::path::Path, relative: &std::path::Path) -> Vec<String> {
        let source = std::fs::read_to_string(root.join(relative)).unwrap();
        let product = text(&compact(&without_test_items(&lex(&source))));
        let dir = root.join(relative).parent().unwrap().to_path_buf();
        let root = root.canonicalize().unwrap();
        let mut found = Vec::new();
        for (at, _) in product.match_indices("#[path=") {
            let named = product[at..].split('"').nth(1).unwrap_or_default();
            let Ok(target) = dir.join(named).canonicalize() else {
                continue;
            };
            let inside = target.strip_prefix(&root).ok();
            if inside.and_then(skipped_entry).is_some() {
                found.push(format!("src/{}: #[path] names {named}", relative.display()));
            }
        }
        found
    }

    /// The deciding rule of
    /// `skipped_files_outside_src_are_test_only_and_no_product_path_names_one`.
    #[test]
    fn a_module_is_test_only_when_declared_only_under_the_marker() {
        assert!(declared_test_only("#[cfg(test)]\nmod tests;\n", "tests"));
        let with_path = "#[cfg(test)]\n#[path = \"own/tests.rs\"]\nmod tests;\n";
        assert!(declared_test_only(with_path, "tests"));
        let quoted = "#[cfg(test)]\nmod tests;\nconst S: &str = \"mod tests;\";\n";
        assert!(declared_test_only(quoted, "tests"));
        // Declared without the attribute: reported.
        assert!(!declared_test_only("mod tests;\n", "tests"));
        assert!(!declared_test_only("pub(crate)   mod\ntests;\n", "tests"));
        // A literal is no declaration.
        assert!(!declared_test_only(
            "const S: &str = \"mod tests;\";\n",
            "tests"
        ));
        // Another module's name does not count.
        assert!(!declared_test_only(
            "#[cfg(test)]\nmod tests_two;\n",
            "tests"
        ));
    }

    /// The union of the walkers' skip rules, and the entry each skipped
    /// file is declared by.
    #[test]
    fn a_skipped_file_is_owned_by_its_first_tests_directory_or_itself() {
        let entry = |path: &str| skipped_entry(std::path::Path::new(path));
        let owned = |path: &str| Some(std::path::PathBuf::from(path));
        assert_eq!(entry("a/tests/b/c.rs"), owned("a/tests"));
        assert_eq!(entry("a/tests.rs"), owned("a/tests.rs"));
        assert_eq!(entry("test_log.rs"), owned("test_log.rs"));
        assert_eq!(entry("a/b.rs"), None);
        assert_eq!(entry("a/my_tests.rs"), None);
    }

    /// The bundled cover pictures are decoded in one place, `open_window`
    /// (that it is before the source is made is pinned by
    /// `the_source_is_given_the_systems_reader_demand`). Counted are calls,
    /// in the text [`compact_sources_outside_tests`] gives, of every file
    /// but `src/artwork.rs` (which holds the definitions and `load`'s call
    /// of `load_with`): `load_with(` occurs once in `src`, `examples` and
    /// `benches`, inside `open_window`, and the name `load_with` never
    /// occurs there without a `(` right after it, so an import under another
    /// name or a reference to the function fails; and no file under `src`
    /// calls the artwork module's `load()`, by its path (`artwork::load(`)
    /// or, where the file imports it, by its bare name. The examples may
    /// call `artwork::load()`. What remains: `load` imported under another
    /// name and called by it, or passed as a reference, is not seen. The
    /// names are assembled with `concat!` so this test's own text does not
    /// count.
    #[test]
    fn the_artwork_is_decoded_in_one_place() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let definitions = root.join("src").join("artwork.rs");
        let decode = concat!("load", "_with(");
        let path_load = concat!("artwork::", "load(");
        let mut decodes = 0;
        for (path, text) in compact_sources_outside_tests(&["src", "examples", "benches"]) {
            if path == definitions {
                continue;
            }
            decodes += text.matches(decode).count();
            let name = concat!("load", "_with");
            let not_called = text
                .match_indices(name)
                .filter(|&(at, _)| {
                    let before = text[..at].chars().next_back();
                    let after = text[at + name.len()..].chars().next();
                    !before.is_some_and(is_identifier)
                        && !after.is_some_and(is_identifier)
                        && after != Some('(')
                })
                .count();
            assert_eq!(not_called, 0, "{name} not called: {}", path.display());
            if path.starts_with(root.join("src")) {
                assert_eq!(text.matches(path_load).count(), 0, "{}", path.display());
                if imports_artworks_load(&text) {
                    let bare = text
                        .match_indices(concat!("load", "()"))
                        .filter(|&(at, _)| {
                            !text[..at].chars().next_back().is_some_and(is_identifier)
                        })
                        .count();
                    assert_eq!(bare, 0, "{}", path.display());
                }
            }
        }
        assert_eq!(decodes, 1, "{decode} outside tests");
        let file = compact_outside_tests(include_str!("main.rs"));
        let start = file.find("fnopen_window(").unwrap();
        let end = start + file[start..].find("fnfallback_theme_for(").unwrap();
        assert_eq!(file[start..end].matches(decode).count(), 1);
    }

    /// Whether a compact source (no whitespace) imports `load` from the
    /// artwork module: `…artwork::load;`, or `load` (or `load as …`) in an
    /// `…artwork::{…}` group.
    fn imports_artworks_load(text: &str) -> bool {
        if text.contains(concat!("artwork::", "load;")) {
            return true;
        }
        text.match_indices("artwork::{").any(|(at, open)| {
            let group = &text[at + open.len()..];
            let group = &group[..group.find('}').unwrap_or(group.len())];
            group
                .split(',')
                .any(|item| item == "load" || item.starts_with("loadas"))
        })
    }

    /// [`occurrences_in`] for the crate's `src` directory.
    fn occurrences_in_src(pattern: &str) -> std::collections::BTreeMap<String, usize> {
        occurrences_in("src", pattern)
    }

    /// Where `pattern` occurs in the code of every `.rs` file under the
    /// crate's directory `dir`, as the file's path from `dir` (with `/`) and
    /// the count. Read by lines (so a CRLF checkout reads as LF), with
    /// everything after `//` dropped (doc comments `///` and `//!` too). An
    /// occurrence counts when no identifier character comes before it, nor
    /// after it when `pattern` ends in one, so a name never matches inside a
    /// longer name.
    fn occurrences_in(dir: &str, pattern: &str) -> std::collections::BTreeMap<String, usize> {
        let identifier = |c: char| c.is_alphanumeric() || c == '_';
        let open_end = pattern.chars().next_back().is_some_and(identifier);
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
        let mut pending = vec![src.clone()];
        let mut counts = std::collections::BTreeMap::new();
        while let Some(path) = pending.pop() {
            if path.is_dir() {
                pending.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path)
                .unwrap()
                .replace("\r\n", "\n");
            let count: usize = text
                .lines()
                .map(|line| line.split("//").next().unwrap_or(""))
                .map(|code| {
                    code.match_indices(pattern)
                        .filter(|&(at, _)| {
                            let before = code[..at].chars().next_back();
                            let after = code[at + pattern.len()..].chars().next();
                            !before.is_some_and(identifier)
                                && !(open_end && after.is_some_and(identifier))
                        })
                        .count()
                })
                .sum();
            if count > 0 {
                let relative = path.strip_prefix(&src).unwrap();
                let parts: Vec<_> = relative.iter().map(|p| p.to_string_lossy()).collect();
                counts.insert(parts.join("/"), count);
            }
        }
        counts
    }

    /// Every load of ONNX Runtime goes through the function that narrows
    /// where its imports are searched: that function is defined in `harden`
    /// and handed to the vision crate in one place, `loaded_runtime`, the
    /// one call of the entry that takes it; the entry without it is never
    /// called. The names are assembled with `concat!` so this test's own
    /// text does not count.
    #[test]
    fn the_import_search_function_is_named_only_in_harden_and_once_in_loaded_runtime() {
        let narrowing = occurrences_in_src(concat!("narrow_library", "_import_search"));
        assert_eq!(
            narrowing.get("pipeline/yunet.rs"),
            Some(&1),
            "{narrowing:?}"
        );
        assert!(narrowing.contains_key("harden.rs"), "{narrowing:?}");
        assert_eq!(narrowing.len(), 2, "{narrowing:?}");
        let with_hook = occurrences_in_src(concat!("onnx_runtime", "_before_load"));
        let once_in_loaded_runtime = [(String::from("pipeline/yunet.rs"), 1)];
        assert_eq!(with_hook, once_in_loaded_runtime.into(), "{with_hook:?}");
        let without_hook = occurrences_in_src(concat!("onnx_runtime", "("));
        assert!(without_hook.is_empty(), "{without_hook:?}");
    }

    /// The loop's real wait for a frame is the capture timeout for every
    /// loop the product starts: the entry that takes another wait is named
    /// in the product's code only where it is defined and where `start`
    /// calls it, and among the examples only once, by the replay tool's
    /// `start` for its lockstep mode (its paced mode, which measures the
    /// product's loop, starts through `start` itself). The name is
    /// assembled with `concat!` so this test's own text does not count.
    #[test]
    fn the_frame_wait_entry_is_called_only_by_start_and_the_replay_tools_lockstep_mode() {
        let entry = concat!("start_with", "_frame_wait");
        let in_src = occurrences_in("src", entry);
        let definition_and_starts_call = [(String::from("pipeline/mod.rs"), 2)];
        assert_eq!(in_src, definition_and_starts_call.into(), "{in_src:?}");
        let in_examples = occurrences_in("examples", entry);
        let lockstep_start = [(String::from("replay_measure/main.rs"), 1)];
        assert_eq!(in_examples, lockstep_start.into(), "{in_examples:?}");
    }

    /// egui-winit sets winit's undecorated-shadow flag again on a decorations
    /// command and for every new viewport's window, while
    /// `platform::clear_undecorated_shadow` clears it once, at creation. So
    /// the crate sends no decorations command, opens no second viewport, and
    /// sets decorations once, in `window/chrome.rs`'s builder. The names are
    /// assembled with `concat!` so this test's own text does not count.
    #[test]
    fn garim_never_sets_its_windows_decorations_again() {
        for needle in [
            concat!("show_viewport", "_deferred"),
            concat!("show_viewport", "_immediate"),
            concat!("Decorations", "("),
        ] {
            let found = occurrences_in_src(needle);
            assert!(found.is_empty(), "{needle}: {found:?}");
        }
        let builder = occurrences_in_src(concat!("with_decorations", "("));
        let once_in_chrome = [(String::from("window/chrome.rs"), 1)];
        assert_eq!(builder, once_in_chrome.into(), "{builder:?}");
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
        let main_only = mains_body();
        let call = main_only.replace(",)", ")");
        assert!(
            call.contains(",&mutstd::io::stderr())"),
            "main is: {main_only}"
        );
        let reads_lock_messages = concat!(
            ",garim_app::start::CameraReads{",
            "event:||garim_vcam::take_launch_event(LAUNCH_EVENT_BOUND),",
            "console:garim_vcam::console_session,},",
            "take_instance_lock,&mutstd::io::stderr())"
        );
        assert!(call.contains(reads_lock_messages), "main is: {main_only}");
    }

    /// The window's picture holds the preview, which in the product is the
    /// camera's picture: `main` passes no `Shot`, and `run` hands the
    /// parts' one to the app by one line. Read through [`product_text`].
    #[test]
    fn the_product_never_asks_for_the_windows_picture() {
        let main = product_text(include_str!("main.rs"));
        assert_eq!(main.matches("shot:").count(), 1, "shot: in main");
        assert_eq!(main.matches("shot:None,").count(), 1, "shot:None, in main");
        let app = product_text(include_str!("window/app.rs"));
        let start = app.find("pubfnrun(").expect("run");
        let end = start + app[start..].find("Box::new(app)").expect("the app");
        let handed = "app.shot=ShotState::from(parts.shot);";
        assert_eq!(
            app[start..end].matches(handed).count(),
            1,
            "{handed} in run"
        );
    }

    /// `source`'s product code as the repository's scanner reads it, with
    /// whitespace outside literals removed: the form the needles below are
    /// written in. The scanner removes comments and each item marked
    /// exactly `#[cfg(test)]` at an item position, wherever in the file it
    /// stands; anything it cannot measure stays and is read as product
    /// code, which can only make a guard stricter. A literal's text is
    /// kept, so a call spelt in a string is found too.
    fn product_text(source: &str) -> String {
        text(&compact(&without_test_items(&lex(source))))
    }

    /// A file is read on past a test item: product code after it is kept,
    /// and only the item itself is dropped.
    #[test]
    fn product_text_reads_past_a_test_item() {
        let source = concat!(
            "fn a() {}\n#[cfg(test)]\nfn t() { hidden_in_test(); }\n",
            "fn late() { request_screenshot(); }\n"
        );
        let read = product_text(source);
        assert!(read.contains("fna(){}"), "{read}");
        assert!(read.contains("request_screenshot"), "{read}");
        assert!(!read.contains("hidden_in_test"), "{read}");
    }

    /// For each shipped language but English, counted in the product code
    /// of `src` (read through [`product_text`]): its tag as a string
    /// literal (`"ko"`) stands only in `i18n.rs`, twice (`Locale::tag` and
    /// the `files!` line); `Locale::Ko` stands in `i18n.rs` (any number of
    /// times: the table's own matches) and once in `settings_view.rs` (the
    /// Language select's entry, labelled through `Locale::endonym_id`);
    /// `LanguageChoice::Ko` stands twice in `i18n.rs`
    /// (`LanguageChoice::locale` and `fixed`), once in `settings.rs`
    /// (`ALL_LANGUAGES`) and once in `settings_view.rs` (`LANGUAGES`). A tag
    /// literal that product code also uses for something else is counted
    /// with those uses ([`other_uses`]). Those
    /// two hand lists are held to `Locale::SHIPPED` by their own tests
    /// (`the_languages_are_system_then_the_shipped_ones` and
    /// `language_row_lists_no_pseudo_locale`). English is left out: its tag
    /// is also the fallback's and the English licence texts'.
    #[test]
    fn no_second_list_of_languages_stands_in_product_code() {
        use garim_app::i18n::Locale;
        let files = app_product_texts();
        let at = |file: &str, count: usize| (format!("src/{file}"), count);
        for locale in Locale::SHIPPED.into_iter().filter(|l| *l != Locale::En) {
            let tag = format!("\"{}\"", locale.tag());
            let mut expected_tag: Vec<(String, usize)> = other_uses(locale)
                .iter()
                .map(|(file, count)| at(file, *count))
                .chain([at("i18n.rs", 2)])
                .collect();
            expected_tag.sort();
            assert_eq!(
                occurrences(&files, &tag),
                expected_tag,
                "{tag}: besides i18n.rs, only the uses `other_uses` names \
                 (the stored camera's key and a debug field); update \
                 `other_uses` if a legitimate use was added"
            );
            let named = format!("Locale::{locale:?}");
            let outside: Vec<(String, usize)> = occurrences(&files, &named)
                .into_iter()
                .filter(|(name, _)| name != "src/i18n.rs")
                .collect();
            assert_eq!(outside, [at("window/settings_view.rs", 1)], "{named}");
            let chosen = format!("LanguageChoice::{locale:?}");
            let expected = [
                at("i18n.rs", 2),
                at("settings.rs", 1),
                at("window/settings_view.rs", 1),
            ];
            assert_eq!(occurrences(&files, &chosen), expected, "{chosen}");
        }
    }

    /// The product files (under `src/`) that use `locale`'s tag literal for
    /// something other than the language, with how often; checked by
    /// `no_second_list_of_languages_stands_in_product_code`.
    fn other_uses(locale: garim_app::i18n::Locale) -> &'static [(&'static str, usize)] {
        use garim_app::i18n::Locale;
        match locale {
            Locale::En
            | Locale::Ko
            | Locale::De
            | Locale::Fr
            | Locale::Es
            | Locale::PtBr
            | Locale::Pl
            | Locale::Tr
            | Locale::Ru
            | Locale::Uk
            | Locale::Ja
            | Locale::Pseudo => &[],
            // `"id"` is also the key of the stored camera's identifier in
            // the settings file's `[camera]` table (read and written) and a
            // field name in `artwork.rs`'s `Debug` output.
            Locale::Id => &[("artwork.rs", 1), ("settings.rs", 2)],
        }
    }

    /// Every `.rs` file under the crate's directory `dir`, as its path from
    /// the crate (with `/`) and its [`product_text`]; none when `dir` does
    /// not exist.
    fn product_texts_under(dir: &str) -> Vec<(String, String)> {
        let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut pending = vec![crate_dir.join(dir)];
        let mut files = Vec::new();
        while let Some(path) = pending.pop() {
            if path.is_dir() {
                pending.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let shown = path.strip_prefix(crate_dir).unwrap().to_string_lossy();
                let source = std::fs::read_to_string(&path).unwrap();
                files.push((shown.replace('\\', "/"), product_text(&source)));
            }
        }
        files
    }

    /// The crate's product files under `src`, as `product_sources` walks
    /// them (whole test files left out), each named `src/<path>` with its
    /// [`product_text`].
    fn app_product_texts() -> Vec<(String, String)> {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        sources_under(&src, "src/")
            .into_iter()
            .map(|(shown, source)| (shown, product_text(&source)))
            .collect()
    }

    /// Each file of `files` (name, text) in which `needle` occurs, with
    /// how often, sorted by name.
    fn occurrences(files: &[(String, String)], needle: &str) -> Vec<(String, usize)> {
        let mut found: Vec<(String, usize)> = files
            .iter()
            .filter_map(|(name, text)| {
                let count = text.matches(needle).count();
                (count > 0).then(|| (name.clone(), count))
            })
            .collect();
        found.sort();
        found
    }

    /// The names of the manifests among `manifests` (name, text) that
    /// mention `feature`.
    fn manifests_naming(manifests: &[(String, String)], feature: &str) -> Vec<String> {
        manifests
            .iter()
            .filter(|(_, text)| text.contains(feature))
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// The workspace's root `Cargo.toml` and the manifest of every member
    /// its `members` names, as a name from the workspace's root and the
    /// text. An entry ending in `/*` stands for every directory under it
    /// that holds a `Cargo.toml`; any other entry is the member's path.
    fn workspace_manifests() -> Vec<(String, String)> {
        let workspace = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let root = std::fs::read_to_string(workspace.join("Cargo.toml")).unwrap();
        let table: toml::Table = root.parse().unwrap();
        let members = table["workspace"]["members"].as_array().unwrap();
        let mut dirs = Vec::new();
        for member in members {
            let member = member.as_str().unwrap();
            let Some(parent) = member.strip_suffix("/*") else {
                dirs.push(member.to_owned());
                continue;
            };
            for entry in std::fs::read_dir(workspace.join(parent)).unwrap() {
                let path = entry.unwrap().path();
                if path.join("Cargo.toml").is_file() {
                    let name = path.file_name().unwrap().to_string_lossy();
                    dirs.push(format!("{parent}/{name}"));
                }
            }
        }
        let mut manifests = vec![("Cargo.toml".to_owned(), root.clone())];
        for dir in dirs {
            let name = format!("{dir}/Cargo.toml");
            let text = std::fs::read_to_string(workspace.join(&name)).unwrap();
            manifests.push((name, text));
        }
        manifests
    }

    /// The picture of the window leaves it one way: the one screenshot
    /// request in `window/app.rs`, whose callback is the `Shot`'s. No other
    /// product code asks for pixels, builds or names a `Shot` beside its
    /// declaration, and only the development example sets one. eframe's
    /// `__screenshot` feature (a picture saved to a path from the
    /// environment) is named in no workspace manifest. Every file through
    /// [`product_text`].
    #[test]
    fn the_windows_picture_has_one_way_out() {
        let src = app_product_texts();
        // Files with a `#[cfg(test)]` item before product code are read.
        for read in ["src/platform/mod.rs", "src/window/mod.rs", "src/lib.rs"] {
            assert!(src.iter().any(|(name, _)| name == read), "{read}");
        }
        let app = vec![("src/window/app.rs".to_owned(), 1)];
        assert_eq!(occurrences(&src, "ViewportCommand::Screenshot"), app);
        assert_eq!(occurrences(&src, "ScreenshotCallback"), app);
        assert_eq!(occurrences(&src, "Shot{"), app);
        assert_eq!(occurrences(&src, "pubstructShot{"), app);
        let none = ["Shot::", "shot:Some", "request_screenshot", "read_pixels"];
        for needle in none.into_iter().chain(["read_screen_rgb", "copy_image"]) {
            assert_eq!(occurrences(&src, needle), Vec::new(), "{needle}");
        }
        let others: Vec<_> = ["examples", "tests", "benches"]
            .into_iter()
            .flat_map(product_texts_under)
            .collect();
        for read in ["examples/replay_measure/main.rs", "benches/preview.rs"] {
            assert!(others.iter().any(|(name, _)| name == read), "{read}");
        }
        let example = vec![("examples/fake_video.rs".to_owned(), 1)];
        assert_eq!(occurrences(&others, "Shot{"), example);
        for needle in ["Shot::", "shot:Some"] {
            for (name, _) in occurrences(&others, needle) {
                assert_eq!(name, "examples/fake_video.rs", "{needle}");
            }
        }
        let manifests = workspace_manifests();
        let names: Vec<&str> = manifests.iter().map(|(name, _)| name.as_str()).collect();
        for member in [
            "crates/garim-app/Cargo.toml",
            "platform/linux/garim-camera-helper/Cargo.toml",
        ] {
            assert!(names.contains(&member), "{member} in {names:?}");
        }
        assert_eq!(
            manifests_naming(&manifests, "__screenshot"),
            Vec::<String>::new()
        );
        // The helper sees a feature where one is named.
        let named = [(
            "x".to_owned(),
            r#"eframe = { features = ["__screenshot"] }"#.to_owned(),
        )];
        assert_eq!(manifests_naming(&named, "__screenshot"), ["x"]);
    }
}
