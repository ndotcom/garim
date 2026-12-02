// SPDX-License-Identifier: GPL-3.0-or-later
//! The child of the device tests (`tests/loopback.rs`), not product code:
//! feeds Garim Camera's v4l2loopback device through `LoopbackCamera` with
//! one synthetic colour field, about 30 frames a second, until its
//! standard input closes or it is killed.
//!
//! ```text
//! loopback_feed <red|green|blue> [--hold]
//! ```
//!
//! It calls `start()` and then sends, every 33 ms, as the host's output
//! stage does on each pass. `--hold`: a writer that calls `start()` every
//! 33 ms while it answers `WaitForDevice`, then, having taken the device
//! (and so primed it), writes no frame of its own and starts no more. It
//! does not reproduce the holder that answers a second `S_FMT` with
//! `EBUSY` (a mapping that outlived its descriptor); only the unit test
//! `a_locked_device_with_a_reader_is_not_taken` covers that. Its camera
//! reads the camera helper's holding lock under `XDG_CONFIG_HOME` (or
//! `$HOME/.config`), so the device tests give each child a scratch one.
//! Every line on standard output is one of:
//! `start_error=<recovery>` when a start's error differs from the last one
//! printed since a start last succeeded or rested (`Restart` or `Fatal`
//! end the run with exit status 5);
//! `failed_start_us tries=<n> min=<us> median=<us> max=<us>`, the time of
//! the failing starts, when a start next takes the device or the run ends
//! (the median of the first 1024 of them);
//! `start_us=<n>`, how long a `start()` that took the device took (the
//! take, priming included), and `started primed_monotonic_us=<n>`,
//! `CLOCK_MONOTONIC` in microseconds when it returned, both once per take
//! (a start that answers `Ok` while the session reads `NotFeeding`, after
//! one that did not feed); `resting` when a start answers `Ok` without a
//! take (the session `Owner` while not fed because of a start: Garim's
//! camera helper holds the device), once per entry into that state; `session=<state>
//! readers=<count>` whenever either signal changes; `sent` after the first
//! frame sent; `send_error=<recovery>` for each failed send; `stopped`
//! when its standard input has closed and the camera was dropped (which
//! closes the device, as a host that quits does), after which it exits
//! with 0. Exit status 1: its standard output could not be written; 2:
//! usage; 7: not Linux.
//!
//! Privacy: the only pixels are the colour field; it reads no camera.

#[cfg(target_os = "linux")]
mod linux {
    use std::io::{self, Write};
    use std::process::ExitCode;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use garim_core::test_support::{fake_plan, fixed_generation};
    use garim_core::{
        CaptureTime, Cover, CoverInput, CoverPlan, FrameBuffer, FrameMut, FrameSize, PixelFormat,
        PolicyConfig, PolicyOutput, Recovery, StageError, compose,
    };
    use garim_vcam::{
        LoopbackCamera, ReaderCount, SendOutcome, SessionState, Signals, VirtualCamera,
    };

    /// Fills every pixel with one BGRA value.
    struct Fill([u8; 4]);

    impl Cover for Fill {
        fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
            for pixel in out.plane_mut().0.as_chunks_mut::<4>().0 {
                *pixel = self.0;
            }
            Ok(())
        }
    }

    fn colour(name: &str) -> Option<[u8; 4]> {
        match name {
            "red" => Some([0, 0, 255, 255]),
            "green" => Some([0, 255, 0, 255]),
            "blue" => Some([255, 0, 0, 255]),
            _ => None,
        }
    }

    /// Prints the signals when they differ from `last`.
    fn report(
        out: &mut impl Write,
        signals: &Signals,
        last: &mut Option<(SessionState, ReaderCount)>,
    ) -> io::Result<()> {
        let now = (signals.session(), signals.readers());
        if *last != Some(now) {
            writeln!(out, "session={:?} readers={:?}", now.0, now.1)?;
            out.flush()?;
            *last = Some(now);
        }
        Ok(())
    }

    /// A thread that reads standard input to its end, then sets the flag.
    fn watch_input() -> (Arc<AtomicBool>, JoinHandle<()>) {
        let ended = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&ended);
        let watcher = std::thread::spawn(move || {
            let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
            flag.store(true, Ordering::Release);
        });
        (ended, watcher)
    }

    /// `CLOCK_MONOTONIC` in microseconds, the clock the module's timers
    /// and the device tests read.
    fn monotonic_us() -> u64 {
        let mut now = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `now` is a live, writable `timespec`, which is all
        // `clock_gettime` writes to.
        let _ = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
        let seconds = u64::try_from(now.tv_sec).unwrap_or(0);
        let nanos = u64::try_from(now.tv_nsec).unwrap_or(0);
        seconds * 1_000_000 + nanos / 1_000
    }

    /// The most failing starts' times kept for the median; the count, the
    /// minimum and the maximum cover every one.
    const FAILED_KEPT: usize = 1024;

    /// The failing starts' times since the last line about them.
    #[derive(Default)]
    struct Failed {
        tries: usize,
        min: u128,
        max: u128,
        /// The first `FAILED_KEPT` times, for the median.
        kept: Vec<u128>,
    }

    impl Failed {
        fn push(&mut self, took: u128) {
            self.min = if self.tries == 0 {
                took
            } else {
                self.min.min(took)
            };
            self.max = self.max.max(took);
            self.tries += 1;
            if self.kept.len() < FAILED_KEPT {
                self.kept.push(took);
            }
        }

        /// One line with the times, if there were any, and a fresh record.
        /// The median is of the first `FAILED_KEPT` tries.
        fn print(&mut self, out: &mut impl Write) -> io::Result<()> {
            if self.tries == 0 {
                return Ok(());
            }
            self.kept.sort_unstable();
            let median = self.kept[self.kept.len() / 2];
            writeln!(
                out,
                "failed_start_us tries={} min={} median={median} max={}",
                self.tries, self.min, self.max
            )?;
            *self = Failed::default();
            Ok(())
        }
    }

    /// Calls `start()` every 33 ms while it answers `WaitForDevice`.
    /// `Ok(None)` once it feeds; `Ok(Some(status))` when the run ends here.
    fn start_until_fed(
        camera: &mut LoopbackCamera,
        signals: &Signals,
        ended: &AtomicBool,
        out: &mut impl Write,
    ) -> io::Result<Option<u8>> {
        let mut failed = Failed::default();
        let mut last_error = None;
        let mut last = None;
        loop {
            if ended.load(Ordering::Acquire) {
                failed.print(out)?;
                return Ok(Some(0));
            }
            let began = Instant::now();
            let started = camera.start();
            let primed = monotonic_us();
            let took = began.elapsed().as_micros();
            let error = match started {
                Ok(()) => {
                    failed.print(out)?;
                    writeln!(out, "start_us={took}")?;
                    writeln!(out, "started primed_monotonic_us={primed}")?;
                    return Ok(None);
                }
                Err(error) => error,
            };
            if last_error != Some(error.recovery) {
                writeln!(out, "start_error={:?}", error.recovery)?;
                last_error = Some(error.recovery);
            }
            if error.recovery != Recovery::WaitForDevice {
                failed.print(out)?;
                return Ok(Some(5));
            }
            failed.push(took);
            report(out, signals, &mut last)?;
            std::thread::sleep(Duration::from_millis(33));
        }
    }

    fn feed(pixel: [u8; 4], hold: bool, out: &mut impl Write) -> io::Result<u8> {
        let Ok(mut camera) = LoopbackCamera::new() else {
            writeln!(out, "start_error=Fatal")?;
            return Ok(5);
        };
        let signals = camera.signals();
        let (ended, watcher) = watch_input();
        let status = if hold {
            hold_until_ended(&mut camera, &signals, &ended, watcher, out)?
        } else {
            feed_until_ended(&mut camera, &signals, pixel, &ended, out)?
        };
        drop(camera);
        if status == 0 {
            writeln!(out, "stopped")?;
        }
        Ok(status)
    }

    /// `--hold`: takes the device once, then waits for standard input to
    /// close.
    fn hold_until_ended(
        camera: &mut LoopbackCamera,
        signals: &Signals,
        ended: &AtomicBool,
        watcher: JoinHandle<()>,
        out: &mut impl Write,
    ) -> io::Result<u8> {
        if let Some(status) = start_until_fed(camera, signals, ended, out)? {
            return Ok(status);
        }
        report(out, signals, &mut None)?;
        let _ = watcher.join();
        Ok(0)
    }

    /// What the feed loop printed last, so each line comes once per change.
    struct Said {
        /// A take succeeded and no start or send has failed since.
        fed: bool,
        /// Not fed because of a start (none has fed yet, or the last one
        /// failed), not because a send failed: only then is an `Ok` with
        /// the session `Owner` a rest. A send that failed with `Retry` on a
        /// conversion leaves the transport feeding, and its next start
        /// answers `Ok` with `Owner` too.
        unfed_by_start: bool,
        resting: bool,
        /// Cleared when a start succeeds or rests, so a later waiting
        /// period prints its error again.
        last_error: Option<Recovery>,
        failed: Failed,
    }

    impl Default for Said {
        fn default() -> Said {
            Said {
                fed: false,
                unfed_by_start: true,
                resting: false,
                last_error: None,
                failed: Failed::default(),
            }
        }
    }

    /// One pass's `start()` and its lines; `Some(5)` when its error ends
    /// the run.
    fn start_pass(
        camera: &mut LoopbackCamera,
        signals: &Signals,
        said: &mut Said,
        out: &mut impl Write,
    ) -> io::Result<Option<u8>> {
        let began = Instant::now();
        let started = camera.start();
        let primed = monotonic_us();
        let took = began.elapsed().as_micros();
        match started {
            Ok(()) if signals.session() == SessionState::NotFeeding => {
                said.resting = false;
                said.last_error = None;
                if !said.fed {
                    said.failed.print(out)?;
                    writeln!(out, "start_us={took}")?;
                    writeln!(out, "started primed_monotonic_us={primed}")?;
                    said.fed = true;
                }
            }
            Ok(())
                if signals.session() == SessionState::Owner && !said.fed && said.unfed_by_start =>
            {
                said.last_error = None;
                if !said.resting {
                    writeln!(out, "resting")?;
                    said.resting = true;
                }
            }
            Ok(()) => {}
            Err(error) => {
                said.fed = false;
                said.unfed_by_start = true;
                said.resting = false;
                if said.last_error != Some(error.recovery) {
                    writeln!(out, "start_error={:?}", error.recovery)?;
                    said.last_error = Some(error.recovery);
                }
                if error.recovery != Recovery::WaitForDevice {
                    said.failed.print(out)?;
                    return Ok(Some(5));
                }
                said.failed.push(took);
            }
        }
        Ok(None)
    }

    /// A start and a send of the colour field, about 30 times a second,
    /// until standard input closes.
    fn feed_until_ended(
        camera: &mut LoopbackCamera,
        signals: &Signals,
        pixel: [u8; 4],
        ended: &AtomicBool,
        out: &mut impl Write,
    ) -> io::Result<u8> {
        let size = FrameSize::new(1280, 720).map_err(io::Error::other)?;
        let input = FrameBuffer::new(PixelFormat::Bgra8, size).map_err(io::Error::other)?;
        let time = CaptureTime::from_duration(Duration::ZERO);
        let plan: CoverPlan = fake_plan(
            input.frame(fixed_generation(1), 0, time).stamp(),
            PolicyOutput::NoPerson,
            &[],
        );
        let config = PolicyConfig::default();
        let mut cover = Fill(pixel);
        let mut sent = false;
        let mut last = None;
        let mut said = Said::default();
        while !ended.load(Ordering::Acquire) {
            if let Some(status) = start_pass(camera, signals, &mut said, out)? {
                return Ok(status);
            }
            let outcome = camera.send_with(|loan| {
                let id = loan.id();
                let frame = input.frame(fixed_generation(1), 0, time);
                compose(frame, &plan, &config, &mut cover, loan)
                    .publish(id)
                    .ok()
            });
            match outcome {
                Ok(SendOutcome::Sent) if !sent => {
                    sent = true;
                    writeln!(out, "sent")?;
                }
                Ok(_) => {}
                Err(error) => {
                    said.fed = false;
                    said.unfed_by_start = false;
                    writeln!(out, "send_error={:?}", error.recovery)?;
                }
            }
            report(out, signals, &mut last)?;
            std::thread::sleep(Duration::from_millis(33));
        }
        said.failed.print(out)?;
        Ok(0)
    }

    pub(super) fn main() -> ExitCode {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let (pixel, hold) = match args.as_slice() {
            [name] => (colour(name), false),
            [name, flag] if flag == "--hold" => (colour(name), true),
            _ => (None, false),
        };
        let Some(pixel) = pixel else {
            let _ = writeln!(
                io::stderr(),
                "usage: loopback_feed <red|green|blue> [--hold]"
            );
            return ExitCode::from(2);
        };
        let mut out = io::stdout().lock();
        match feed(pixel, hold, &mut out) {
            Ok(status) => ExitCode::from(status),
            Err(_) => ExitCode::from(1),
        }
    }
}

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    use std::io::Write;
    // Nothing is left to report a failure to write this to.
    let _ = writeln!(std::io::stderr(), "loopback_feed runs on Linux only");
    std::process::ExitCode::from(7)
}
