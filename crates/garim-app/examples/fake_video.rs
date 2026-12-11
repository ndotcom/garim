// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's real window on synthetic video, for looking at the window and
//! for smoke runs: `cargo run -p garim-app --example fake_video`, or with
//! the cover style it starts with, `cargo run -p garim-app --example
//! fake_video -- emoji` (`mask`, the default, `mosaic` or `emoji`). So
//! that the badge shows on something other than the first item, `emoji`
//! starts with the cat.
//!
//! Options may stand beside the style word, in any order, each at
//! most once. `--language en` or `--language ko` sets the language the
//! window starts in, as Settings' 언어 would; without it the window
//! follows the system. `--setup <screen>` starts the window on one setup
//! screen (the screens are macOS's; on other systems the example draws
//! them all the same), its seams built from fakes fixed in that state, the
//! fake driver holding the camera system back so the screen stands: `access`
//! (the camera access step: camera access waits for the system's answer,
//! with Garim Camera already set up and listed and the camera system free to
//! open, so it reads "Step 2 of 2"), `checking` (the camera
//! extension's state is not known yet), `install`, `switch-on`,
//! `restart-garim`, `restart-mac`, `move` (not run from
//! `/Applications`), `blocked` (a policy forbids it), `failed`, `finding`
//! (the extension came into place and Garim is finding the camera) and
//! `unreadable` (the extension's state could not be read). No
//! loop runs behind a setup screen, so the picture stands still. A click
//! there changes no state: the fakes count a request and stay as they
//! are; "Open System Settings" opens the real pane; "Quit Garim" quits
//! the example. `--update <look>` draws About's update check row, which
//! the product shows only once a key is compiled in, over a seam that
//! answers without a network (`UpdateSeam::answering`): `idle`, `checking`
//! (shown at once), and `uptodate`, `newer` (0.2.0, released 2026-12-31)
//! and `failed` (shown after a click on the row's button).
//! `--background none | blur | image` sets the stored background effect
//! (default `none`), and `--model present | missing` decides whether the
//! window is told the background model is usable (default `missing`).
//! With `--model missing` a stored effect cannot run: the 배경 row refuses
//! 흐림 and 이미지 and the strip says what is sent, and the loop's
//! segmenter fails to build, as the product's does without its file. With
//! `--model present` the scripted segmenter calls every pixel the person,
//! so no background shows; 이미지 has no picture here and would draw the
//! solid colour. Any other
//! argument, a repeat or a missing value prints
//! one usage line to standard error and exits with 2 before anything is
//! started.
//!
//! It opens no camera and loads no model. The frame loop is the pipeline
//! tests' harness (`tests/pipeline/support.rs`): the fake capture camera,
//! a scripted detector that reports a "face" where a coloured square moves
//! across a checkerboard, the real cover drawn over it, and the fake
//! virtual camera. Under `mask` the demo's moving face is shown blurred,
//! with the note that it is not masked yet: the mask is drawn only on a
//! real face's points, and the demo's scripted landmarks are not a real
//! face's. To see the mask, use a build of the app with a camera. A
//! feeder thread delivers about 30 synthetic frames a
//! second to whichever loop the keeper started; the loop stops and starts
//! with the window as the real one does.
//!
//! Not product code: start-up failures end it with `expect` and a message
//! (the harness itself uses `unwrap`). It sets no environment
//! variable, so the ONNX Runtime switches of `main` do not matter here: no
//! runtime is loaded. Where the system reports no theme, the window is
//! light. It is the real window, so on macOS and Windows a click on an
//! address in About hands it to the system's browser or mail client.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "an example on the tests' harness: a failed start-up ends it with a message"
)]

#[path = "../tests/pipeline/support.rs"]
#[expect(dead_code, reason = "the example uses only part of the harness")]
mod support;

use std::io::Write as _;
use std::process::ExitCode;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use garim_app::i18n::{self, LanguageChoice, Strings};
use garim_app::platform::{self, StartEnvironment};
use garim_app::settings::UserSettings;
use garim_app::source::Source;
use garim_app::updater::{FailureKind, UpdateState};
use garim_app::window::{CameraAccess, DriverSetupSeam, UpdateSeam};
use garim_capture::Access;
use garim_capture::fake::FakeCapture;
use garim_core::{CaptureErrorKind, CoverStyle, StageError};
use garim_render::{BackgroundEffect, EmojiChoice};
use garim_vcam::{DriverSetup, SetupFailure};
use support::{Feed, FeedSource, SEGMENT_FATAL, SegmentBuild, Setup, moving_face, one, script};

/// About 30 frames a second.
const FRAME: Duration = Duration::from_millis(33);

const USAGE: &str = "usage: fake_video [mask | mosaic | emoji] \
    [--setup access | checking | install | switch-on | restart-garim | restart-mac | move | blocked | failed | finding | unreadable] \
    [--language en | ko] [--update idle | checking | uptodate | newer | failed] \
    [--background none | blur | image] [--model present | missing]";

/// Whether the window is told the background model is usable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Model {
    Present,
    Missing,
}

/// What the loop's segmenter build does for `model`: a failed build for a
/// missing model, as the product's factory fails without its file.
fn segmenter_build(model: Model) -> SegmentBuild {
    match model {
        Model::Present => SegmentBuild::Ok,
        Model::Missing => SegmentBuild::Fail(SEGMENT_FATAL),
    }
}

/// Whether the window is told the background model is usable for `model`:
/// it offers the background effects then, and refuses them otherwise.
fn has_segmenter(model: Model) -> bool {
    model == Model::Present
}

/// The newer release `--update newer` answers with.
const NEWER: (&str, &str) = ("0.2.0", "2026-12-31");

/// What `--update` makes the update check answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Idle,
    Checking,
    UpToDate,
    Newer,
    Failed,
}

/// The settings the window starts with for the command line's one optional
/// `argument`; `None` when it names no cover style.
fn starting_settings(argument: Option<&str>) -> Option<UserSettings> {
    let defaults = UserSettings::default();
    let (style, settings) = match argument.unwrap_or("mask") {
        "mask" => (CoverStyle::Mask, defaults),
        "mosaic" => (CoverStyle::Mosaic, defaults),
        "emoji" => (
            CoverStyle::Emoji,
            UserSettings {
                emoji: EmojiChoice::Cat,
                ..defaults
            },
        ),
        _ => return None,
    };
    Some(UserSettings { style, ..settings })
}

/// The setup screen `--setup` names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    Access,
    Checking,
    Install,
    SwitchOn,
    RestartGarim,
    RestartMac,
    Move,
    Blocked,
    Failed,
    Finding,
    Unreadable,
}

/// The command line, checked.
#[derive(Debug, PartialEq)]
struct Options {
    user: UserSettings,
    setup: Option<Screen>,
    /// What the update check answers; `None` draws no row, as the product
    /// without a key.
    update: Option<Answer>,
    model: Model,
}

/// The command line's options, in any order, each at most once; `None`
/// for anything else, which `main` answers with [`USAGE`].
fn parse(mut arguments: impl Iterator<Item = String>) -> Option<Options> {
    let (mut style, mut setup, mut language, mut update) = (None, None, None, None);
    let (mut background, mut model) = (None, None);
    while let Some(argument) = arguments.next() {
        match argument.as_str() {
            "--setup" if setup.is_none() => setup = Some(screen_named(&arguments.next()?)?),
            "--update" if update.is_none() => update = Some(answer_named(&arguments.next()?)?),
            "--language" if language.is_none() => {
                language = Some(match arguments.next()?.as_str() {
                    "en" => LanguageChoice::En,
                    "ko" => LanguageChoice::Ko,
                    _ => return None,
                });
            }
            "--background" if background.is_none() => {
                background = Some(match arguments.next()?.as_str() {
                    "none" => BackgroundEffect::None,
                    "blur" => BackgroundEffect::Blur,
                    "image" => BackgroundEffect::Picture,
                    _ => return None,
                });
            }
            "--model" if model.is_none() => {
                model = Some(match arguments.next()?.as_str() {
                    "present" => Model::Present,
                    "missing" => Model::Missing,
                    _ => return None,
                });
            }
            "--setup" | "--language" | "--update" | "--background" | "--model" => return None,
            _ if style.is_none() => style = Some(argument),
            _ => return None,
        }
    }
    // A word that is not one of the options is taken as the style word
    // and judged by `starting_settings`, the one judge of it; a second such
    // word was refused in the loop above.
    let user = starting_settings(style.as_deref())?;
    Some(Options {
        user: UserSettings {
            language: language.unwrap_or_default(),
            background: background.unwrap_or_default(),
            ..user
        },
        setup,
        update,
        model: model.unwrap_or(Model::Missing),
    })
}

/// What the update check answers for `--update`'s value.
fn answer_named(name: &str) -> Option<Answer> {
    Some(match name {
        "idle" => Answer::Idle,
        "checking" => Answer::Checking,
        "uptodate" => Answer::UpToDate,
        "newer" => Answer::Newer,
        "failed" => Answer::Failed,
        _ => return None,
    })
}

/// The window's update seam for `answer`: unavailable (no row) without
/// one. `None` only if [`NEWER`]'s version does not parse, a fault of
/// this example that `main` reports as a usage error.
fn update_seam(answer: Option<Answer>) -> Option<UpdateSeam> {
    let state = match answer {
        None => return Some(UpdateSeam::unavailable()),
        Some(Answer::Newer) => return UpdateSeam::answering_newer(NEWER.0, NEWER.1),
        Some(Answer::Idle) => UpdateState::Idle,
        Some(Answer::Checking) => UpdateState::Checking,
        Some(Answer::UpToDate) => UpdateState::UpToDate,
        Some(Answer::Failed) => UpdateState::Failed(FailureKind::Connect),
    };
    Some(UpdateSeam::answering(state))
}

fn screen_named(name: &str) -> Option<Screen> {
    Some(match name {
        "access" => Screen::Access,
        "checking" => Screen::Checking,
        "install" => Screen::Install,
        "switch-on" => Screen::SwitchOn,
        "restart-garim" => Screen::RestartGarim,
        "restart-mac" => Screen::RestartMac,
        "move" => Screen::Move,
        "blocked" => Screen::Blocked,
        "failed" => Screen::Failed,
        "finding" => Screen::Finding,
        "unreadable" => Screen::Unreadable,
        _ => return None,
    })
}

/// The state and listing the fake driver setup is fixed in for `screen`;
/// `None` leaves the fake's own (`Unknown`, not looked for yet), which the
/// window draws as "checking". The camera access screen comes only once
/// Garim Camera is set up and listed.
fn driver_state(screen: Screen) -> Option<(DriverSetup, Option<bool>)> {
    let state = match screen {
        Screen::Access => return Some((DriverSetup::Approved, Some(true))),
        Screen::Checking => return None,
        Screen::Install => DriverSetup::NotRequested,
        Screen::SwitchOn => DriverSetup::AwaitingApproval,
        Screen::RestartGarim => DriverSetup::ApprovedNotVisible,
        Screen::RestartMac => DriverSetup::AfterRestart,
        Screen::Move => DriverSetup::Failed(SetupFailure::NotInstalledBundle),
        Screen::Blocked => DriverSetup::Failed(SetupFailure::BlockedByPolicy),
        Screen::Failed => DriverSetup::Failed(SetupFailure::Other),
        Screen::Finding => DriverSetup::Finding,
        Screen::Unreadable => DriverSetup::Failed(SetupFailure::StateUnreadable),
    };
    Some((state, Some(false)))
}

/// The fake driver setup for `screen`: fixed in [`driver_state`]'s state,
/// with the camera system held back (`may_open` false) for every screen
/// but the camera access step, which needs it open. Under a held gate no
/// clock runs, so the screen stands for as long as the example runs; with
/// it open, checking and the finding frame would give way to the main view
/// after their waits.
fn fake_driver(screen: Screen) -> garim_vcam::DriverSetupHandle {
    // The handle holds the fake's state; the control may go.
    let (handle, control) = garim_vcam::fake::driver_setup();
    if let Some((state, listed)) = driver_state(screen) {
        control.set(state, listed);
    }
    control.set_may_open(screen == Screen::Access);
    handle
}

/// The window's camera access and driver setup seams for `setup`: granted
/// and not applicable without one, fakes fixed in its state with one
/// ([`fake_driver`]).
fn seams(setup: Option<Screen>) -> (CameraAccess, DriverSetupSeam) {
    let Some(screen) = setup else {
        // The fake camera system never asks.
        return (CameraAccess::granted(), DriverSetupSeam::not_applicable());
    };
    let handle = fake_driver(screen);
    let access = if screen == Screen::Access {
        let capture = FakeCapture::new();
        capture.access().set(Access::Pending);
        let none = StageError::capture(CaptureErrorKind::Other);
        CameraAccess::of(Source::from_parts(capture, Err(none), Err(none), ()).access_handle())
    } else {
        CameraAccess::granted()
    };
    (access, DriverSetupSeam::of(handle))
}

fn main() -> ExitCode {
    let parsed = parse(std::env::args().skip(1))
        .and_then(|options| Some((update_seam(options.update)?, options)));
    let (
        updates,
        Options {
            user, setup, model, ..
        },
    ) = match parsed {
        Some(parsed) => parsed,
        None => {
            // As `main` writes its start lines: to standard error, with
            // nothing to do if even that fails.
            let _ = writeln!(std::io::stderr(), "{USAGE}");
            return ExitCode::from(2);
        }
    };
    // The logger starts no thread, so the settling below still runs before
    // any thread exists, as ADR-0010 needs on Linux.
    garim_app::start::logging();
    let settled = match platform::settle_start_environment() {
        StartEnvironment::Settled(settled) => settled,
        other => {
            tracing::error!(?other, "no window can open here");
            return ExitCode::FAILURE;
        }
    };
    let (feeds, received) = mpsc::channel();
    let source = FeedSource {
        setups: Arc::new(move |_| Setup {
            detect: script(|n| one(moving_face(n))),
            segmenter_builds: script(move |_| segmenter_build(model)),
            ..Setup::default()
        }),
        feeds,
        started: 0,
    };
    std::thread::Builder::new()
        .name("fake-video-feeder".to_owned())
        .spawn(move || feed(&received))
        .expect("the feeder thread starts");
    let system_languages = i18n::system_languages();
    // As `main` resolves it, so Settings' language row agrees with the text.
    let locale = i18n::resolve(user.language, &system_languages);
    let (access, driver) = seams(setup);
    let parts = garim_app::window::Parts {
        strings: Strings::new(locale),
        system_languages,
        source: Box::new(source),
        user,
        // The example stores no camera: it starts on the default one.
        camera: garim_app::keeper::CameraChoice::Automatic,
        // The example writes nothing: its choices last for the run.
        save_path: None,
        fallback_theme: egui::Theme::Light,
        // The scripted covers (`pipeline/support.rs`) hold no picture.
        whole_frame_picture: false,
        // No picture can be picked: the scripted covers draw none.
        backgrounds: None,
        // `--model` decides whether the window offers the background
        // effects or refuses them.
        has_segmenter: has_segmenter(model),
        // A development window shows no first-run sentence.
        guide: garim_app::settings::Guide::Done,
        access,
        driver,
        updates,
        // A development window never restarts itself.
        restart: garim_app::window::RestartSeam::never(),
        event_loop_hook: None,
    };
    match garim_app::window::run(&settled, parts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failed) => {
            // eframe reports window-system and GL errors: they carry no user
            // data, and may name a system library. The example shows no
            // message box: the line is its whole report.
            tracing::error!(
                error = %failed.error,
                opened = failed.opened,
                "the window could not be opened"
            );
            ExitCode::FAILURE
        }
    }
}

/// Feeds each loop the keeper starts until its capture is closed, then
/// waits for the next. Frame numbers wrap at 2^16, the most the harness's
/// frame tag holds, so the detector's script always reads the number the
/// picture was drawn with.
fn feed(received: &mpsc::Receiver<Feed>) {
    let start = Instant::now();
    let mut n: u32 = 0;
    while let Ok(mut loop_feed) = received.recv() {
        loop {
            let millis = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
            if !loop_feed.deliver_moving(n, millis) {
                break;
            }
            n = (n + 1) % (1 << 16);
            std::thread::sleep(FRAME);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(arguments: &[&str]) -> Option<Options> {
        parse(arguments.iter().map(|&a| a.to_owned()))
    }

    #[test]
    fn no_arguments_is_the_default_style_with_no_setup_and_the_system_language() {
        let options = parsed(&[]).unwrap();
        assert_eq!(options.user.style, CoverStyle::Mask);
        assert_eq!(options.user.language, LanguageChoice::System);
        assert_eq!(options.setup, None);
    }

    #[test]
    fn a_style_and_options_in_any_order() {
        let orders: [&[&str]; 3] = [
            &["emoji", "--setup", "switch-on", "--language", "ko"],
            &["--language", "ko", "emoji", "--setup", "switch-on"],
            &["--setup", "switch-on", "--language", "ko", "emoji"],
        ];
        for order in orders {
            let options = parsed(order).unwrap();
            assert_eq!(options.user.style, CoverStyle::Emoji, "{order:?}");
            assert_eq!(options.user.emoji, EmojiChoice::Cat, "{order:?}");
            assert_eq!(options.user.language, LanguageChoice::Ko, "{order:?}");
            assert_eq!(options.setup, Some(Screen::SwitchOn), "{order:?}");
        }
        let english = parsed(&["--language", "en", "--setup", "restart-mac"]).unwrap();
        assert_eq!(english.user.style, CoverStyle::Mask);
        assert_eq!(english.user.language, LanguageChoice::En);
        assert_eq!(english.setup, Some(Screen::RestartMac));
        let mixed = parsed(&[
            "--model",
            "present",
            "mosaic",
            "--background",
            "blur",
            "--language",
            "en",
        ])
        .unwrap();
        assert_eq!(mixed.user.style, CoverStyle::Mosaic);
        assert_eq!(mixed.user.language, LanguageChoice::En);
        assert_eq!(mixed.user.background, BackgroundEffect::Blur);
        assert_eq!(mixed.model, Model::Present);
    }

    #[test]
    fn the_background_option_sets_the_stored_effect() {
        assert_eq!(parsed(&[]).unwrap().user.background, BackgroundEffect::None);
        let names = [
            ("none", BackgroundEffect::None),
            ("blur", BackgroundEffect::Blur),
            ("image", BackgroundEffect::Picture),
        ];
        for (name, effect) in names {
            let options = parsed(&["--background", name]).unwrap();
            assert_eq!(options.user.background, effect, "{name}");
        }
    }

    #[test]
    fn the_model_option_tells_the_window() {
        assert_eq!(parsed(&[]).unwrap().model, Model::Missing);
        let names = [("present", Model::Present), ("missing", Model::Missing)];
        for (name, model) in names {
            assert_eq!(parsed(&["--model", name]).unwrap().model, model, "{name}");
        }
    }

    #[test]
    fn a_missing_model_fails_the_segmenters_build_and_a_present_one_does_not() {
        assert!(matches!(
            segmenter_build(Model::Missing),
            support::SegmentBuild::Fail(error) if error == support::SEGMENT_FATAL
        ));
        assert!(matches!(
            segmenter_build(Model::Present),
            support::SegmentBuild::Ok
        ));
        assert!(has_segmenter(Model::Present) && !has_segmenter(Model::Missing));
    }

    #[test]
    fn each_screen_maps_to_its_fake_state() {
        let names = [
            ("access", Screen::Access),
            ("checking", Screen::Checking),
            ("install", Screen::Install),
            ("switch-on", Screen::SwitchOn),
            ("restart-garim", Screen::RestartGarim),
            ("restart-mac", Screen::RestartMac),
            ("move", Screen::Move),
            ("blocked", Screen::Blocked),
            ("failed", Screen::Failed),
            ("finding", Screen::Finding),
            ("unreadable", Screen::Unreadable),
        ];
        let mut states = Vec::new();
        for (name, screen) in names {
            assert_eq!(parsed(&["--setup", name]).unwrap().setup, Some(screen));
            // Every screen but the access step stands under a held gate.
            let snapshot = fake_driver(screen).snapshot();
            assert_eq!(snapshot.may_open, screen == Screen::Access, "{name}");
            let fixed = driver_state(screen);
            let state = fixed.map_or(DriverSetup::Unknown, |(state, _)| state);
            assert_eq!(snapshot.state, state, "{name}");
            match screen {
                Screen::Access => {
                    let done = Some((DriverSetup::Approved, Some(true)));
                    assert_eq!(driver_state(screen), done, "{name}");
                }
                Screen::Checking => {
                    assert_eq!(driver_state(screen), None, "{name}");
                }
                _ => {
                    let (state, listed) = driver_state(screen).unwrap();
                    assert_eq!(listed, Some(false), "{name}");
                    assert!(!states.contains(&state), "{name} repeats {state:?}");
                    states.push(state);
                }
            }
        }
        assert_eq!(states.len(), 9);
    }

    #[test]
    fn an_unknown_option_value_or_a_repeat_is_refused() {
        let refused: [&[&str]; 23] = [
            &["--model", "--background", "blur"],
            &["--background", "green"],
            &["--background"],
            &["--background", "blur", "--background", "image"],
            &["--model", "maybe"],
            &["--model"],
            &["--model", "present", "--model", "missing"],
            &["--background", "--model", "present"],
            &["blur"],
            &["whole-face"],
            &["--setup", "nope"],
            &["--colour", "red"],
            &["--setup", "install", "--setup", "failed"],
            &["--language", "fr"],
            &["--language", "system"],
            &["--setup"],
            &["mask", "emoji"],
            &["bogus"],
            &["--setup=install"],
            &[""],
            &["--colour"],
            &["--language", "en", "--language", "ko"],
            &["--language", "ko", "--setup"],
        ];
        for arguments in refused {
            assert_eq!(parsed(arguments), None, "{arguments:?}");
        }
    }

    #[test]
    fn the_update_option_names_each_answer_and_draws_no_row_without_it() {
        assert_eq!(parsed(&[]).unwrap().update, None);
        assert!(update_seam(None).is_some());
        let names = [
            ("idle", Answer::Idle),
            ("checking", Answer::Checking),
            ("uptodate", Answer::UpToDate),
            ("newer", Answer::Newer),
            ("failed", Answer::Failed),
        ];
        for (name, answer) in names {
            let options = parsed(&["emoji", "--update", name, "--language", "ko"]).unwrap();
            assert_eq!(options.update, Some(answer), "{name}");
            assert_eq!(options.user.style, CoverStyle::Emoji, "{name}");
            // `newer`'s fixed version parses: the seam is built.
            assert!(update_seam(Some(answer)).is_some(), "{name}");
        }
        let refused: [&[&str]; 4] = [
            &["--update", "later"],
            &["--update"],
            &["--update", "idle", "--update", "failed"],
            &["--update=idle"],
        ];
        for arguments in refused {
            assert_eq!(parsed(arguments), None, "{arguments:?}");
        }
    }
}
