// SPDX-License-Identifier: GPL-3.0-or-later
//! A test host for the Windows filter: feeds neutral frames into Garim
//! Camera's objects under the product's names (ADR-0021) for the number of
//! seconds given (10 when none), 30 a second, then stops.
//!
//! `cargo run -p garim-vcam --example section_host -- 20`
//!
//! Gives up with exit status 1 after ten seconds of `WaitForDevice` (the
//! names held by another program) or on any other failure, with one line
//! saying which; prints counts only.

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::io::Write;
    let mut err = std::io::stderr();
    match host::run() {
        Ok(sent) => {
            let _ = writeln!(std::io::stdout(), "section_host: sent {sent} frames");
            std::process::ExitCode::SUCCESS
        }
        Err(reason) => {
            // Nothing is left to report a failure to write this to.
            let _ = writeln!(err, "section_host: {reason}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
mod host {
    use std::time::{Duration, Instant};

    use garim_core::{FrameSize, OutputFrame, Recovery};
    use garim_vcam::{SectionCamera, SendOutcome, VirtualCamera};

    const FRAME_INTERVAL: Duration = Duration::from_micros(33_333);
    const START_BOUND: Duration = Duration::from_secs(10);
    /// The longest run asked for: a day.
    const MOST_SECONDS: u64 = 86_400;
    const USAGE: &str = "usage: section_host [seconds, 1 to 86400; 10 when none]";

    /// Feeds for the seconds given; the number of frames sent, or why not.
    pub(super) fn run() -> Result<u64, String> {
        let seconds = match std::env::args().nth(1) {
            Some(text) => text.parse::<u64>().map_err(|_| String::from(USAGE))?,
            None => 10,
        };
        if !(1..=MOST_SECONDS).contains(&seconds) {
            return Err(String::from(USAGE));
        }
        let size = FrameSize::new(1280, 720).map_err(|error| format!("{error:?}"))?;
        let mut camera = SectionCamera::new(size).map_err(|error| format!("new: {error:?}"))?;
        start(&mut camera)?;
        let end = Instant::now() + Duration::from_secs(seconds);
        let mut sent = 0;
        while Instant::now() < end {
            let outcome = camera.send_with(|loan| {
                let id = loan.id();
                OutputFrame::neutral(loan).publish(id).ok()
            });
            match outcome {
                Ok(SendOutcome::Sent) => sent += 1,
                other => return Err(format!("send: {other:?}")),
            }
            std::thread::sleep(FRAME_INTERVAL);
        }
        camera.stop();
        Ok(sent)
    }

    /// Calls `start` on every pass, as the host's loop does (ADR-0023),
    /// for at most `START_BOUND` while the names are held.
    fn start(camera: &mut SectionCamera) -> Result<(), String> {
        let since = Instant::now();
        loop {
            match camera.start() {
                Ok(()) => return Ok(()),
                Err(error) if error.recovery == Recovery::WaitForDevice => {
                    if since.elapsed() > START_BOUND {
                        return Err(String::from("the names stayed held for ten seconds"));
                    }
                    std::thread::sleep(FRAME_INTERVAL);
                }
                Err(error) => return Err(format!("start: {error:?}")),
            }
        }
    }
}

#[cfg(not(windows))]
fn main() -> std::process::ExitCode {
    use std::io::Write;
    // Nothing is left to report a failure to write this to.
    let _ = writeln!(std::io::stderr(), "section_host runs on Windows only");
    std::process::ExitCode::FAILURE
}
