// SPDX-License-Identifier: GPL-3.0-or-later
//! Garim's real window on synthetic video, for looking at the window and
//! for smoke runs: `cargo run -p garim-app --example fake_video`.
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
//! runtime is loaded. It asks nothing of the desktop: where the system
//! reports no theme, the window is light.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "an example on the tests' harness: a failed start-up ends it with a message"
)]

#[path = "../tests/pipeline/support.rs"]
#[expect(dead_code, reason = "the example uses only part of the harness")]
mod support;

use std::process::ExitCode;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use garim_app::i18n::{self, LanguageChoice, Strings};
use garim_app::platform::{self, StartEnvironment};
use garim_app::settings::UserSettings;
use support::{Feed, FeedSource, Setup, moving_face, one, script};

/// About 30 frames a second.
const FRAME: Duration = Duration::from_millis(33);

fn main() -> ExitCode {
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
    let parts = garim_app::window::Parts {
        strings: Strings::new(i18n::resolve(
            LanguageChoice::System,
            &i18n::system_languages(),
        )),
        source: Box::new(source),
        user: UserSettings::default(),
        // The example writes nothing: its choices last for the run.
        save_path: None,
        fallback_theme: egui::Theme::Light,
    };
    match garim_app::window::run(&settled, parts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            // eframe reports window-system and GL errors: they carry no user
            // data, and may name a system library.
            tracing::error!(%error, "the window could not be opened");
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
