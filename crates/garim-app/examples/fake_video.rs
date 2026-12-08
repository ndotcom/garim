// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's real window on synthetic video, for looking at the window and
//! for smoke runs: `cargo run -p garim-app --example fake_video`, or with
//! the cover style it starts with, `cargo run -p garim-app --example
//! fake_video -- emoji` (`mask`, the default, `whole-face`, `mosaic` or
//! `emoji`). So that the tick and the badge show on something other than
//! the first item, `whole-face` starts with the colour 블루 and `emoji`
//! with the cat. Any other argument prints one usage line to standard
//! error and exits with 2 before anything is started.
//!
//! It opens no camera and loads no model. The frame loop is the pipeline
//! tests' harness (`tests/pipeline/support.rs`): the fake capture camera,
//! a scripted detector that reports a "face" where a coloured square moves
//! across a checkerboard, the real cover drawn over it, and the fake
//! virtual camera. A feeder thread delivers about 30 synthetic frames a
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
use garim_app::settings::{Swatch, UserSettings};
use garim_core::CoverStyle;
use garim_render::EmojiChoice;
use support::{Feed, FeedSource, Setup, moving_face, one, script};

/// About 30 frames a second.
const FRAME: Duration = Duration::from_millis(33);

const USAGE: &str = "usage: fake_video [mask | whole-face | mosaic | emoji]";

/// The settings the window starts with for the command line's one optional
/// `argument`; `None` when it names no cover style.
fn starting_settings(argument: Option<&str>) -> Option<UserSettings> {
    let defaults = UserSettings::default();
    let (style, settings) = match argument.unwrap_or("mask") {
        "mask" => (CoverStyle::Mask, defaults),
        "whole-face" => (
            CoverStyle::WholeFace,
            UserSettings {
                colour: Swatch::Blue,
                ..defaults
            },
        ),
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

fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let first = arguments.next();
    let user = match (starting_settings(first.as_deref()), arguments.next()) {
        (Some(user), None) => user,
        _ => {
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
        setups: Arc::new(|_| Setup {
            detect: script(|n| one(moving_face(n))),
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
    let locale = i18n::resolve(LanguageChoice::System, &system_languages);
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
        // A development window shows no first-run sentence.
        guide: garim_app::settings::Guide::Done,
        // The fake camera system never asks.
        access: garim_app::window::CameraAccess::granted(),
        driver: garim_app::window::DriverSetupSeam::not_applicable(),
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
