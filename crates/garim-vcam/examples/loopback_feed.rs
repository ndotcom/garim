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
//! It calls `start()` every 33 ms while it answers `WaitForDevice` (as the
//! host's loop does on each pass), then feeds. `--hold`: a writer that
//! took the device (and so primed it) and writes no frame of its own. It
//! does not reproduce the holder that answers a second `S_FMT` with
//! `EBUSY` (a mapping that outlived its descriptor); only the unit test
//! `a_locked_device_with_a_reader_is_not_taken` covers that. Every line on
//! standard output is one of:
//! `start_error=<recovery>` when a start's error differs from the last one
//! printed (`Restart` or `Fatal` end the run with exit status 5);
//! `failed_start_us tries=<n> min=<us> median=<us> max=<us>`, the time of
//! the failing starts, once the first start succeeds or the run ends;
//! `start_us=<n>`, how long the succeeding `start()` took (the take,
//! priming included); `started primed_monotonic_us=<n>`, `CLOCK_MONOTONIC`
//! in microseconds when that `start()` returned; `session=<state>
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

    /// One line with the failing starts' times, if there were any.
    fn print_failed(out: &mut impl Write, failed: &mut [u128]) -> io::Result<()> {
        if failed.is_empty() {
            return Ok(());
        }
        failed.sort_unstable();
        let (min, median, max) = (
            failed[0],
            failed[failed.len() / 2],
            failed[failed.len() - 1],
        );
        writeln!(
            out,
            "failed_start_us tries={} min={min} median={median} max={max}",
            failed.len()
        )
    }

    /// Calls `start()` every 33 ms while it answers `WaitForDevice`.
    /// `Ok(None)` once it feeds; `Ok(Some(status))` when the run ends here.
    fn start_until_fed(
        camera: &mut LoopbackCamera,
        signals: &Signals,
        ended: &AtomicBool,
        out: &mut impl Write,
    ) -> io::Result<Option<u8>> {
        let mut failed = Vec::new();
        let mut last_error = None;
        let mut last = None;
        loop {
            if ended.load(Ordering::Acquire) {
                print_failed(out, &mut failed)?;
                return Ok(Some(0));
            }
            let began = Instant::now();
            let started = camera.start();
            let primed = monotonic_us();
            let took = began.elapsed().as_micros();
            let error = match started {
                Ok(()) => {
                    print_failed(out, &mut failed)?;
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
                print_failed(out, &mut failed)?;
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
        if let Some(status) = start_until_fed(&mut camera, &signals, &ended, out)? {
            drop(camera);
            if status == 0 {
                writeln!(out, "stopped")?;
            }
            return Ok(status);
        }
        let mut last = None;
        report(out, &signals, &mut last)?;
        if hold {
            let _ = watcher.join();
            drop(camera);
            writeln!(out, "stopped")?;
            return Ok(0);
        }
        send_until_ended(&mut camera, &signals, pixel, &ended, out)?;
        drop(camera);
        writeln!(out, "stopped")?;
        Ok(0)
    }

    /// Sends the colour field about 30 times a second until standard input
    /// closes.
    fn send_until_ended(
        camera: &mut LoopbackCamera,
        signals: &Signals,
        pixel: [u8; 4],
        ended: &AtomicBool,
        out: &mut impl Write,
    ) -> io::Result<()> {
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
        while !ended.load(Ordering::Acquire) {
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
                Err(error) => writeln!(out, "send_error={:?}", error.recovery)?,
            }
            report(out, signals, &mut last)?;
            std::thread::sleep(Duration::from_millis(33));
        }
        Ok(())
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
