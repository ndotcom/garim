// SPDX-License-Identifier: GPL-3.0-or-later
//! A test host for the Windows filter: makes the process's reader watch
//! (`Readers` and `Wake`), then feeds frames into `Frames` under the
//! product's names (ADR-0021 and its amendment of 2026-12-02), 30 a
//! second, then stops.
//!
//! `cargo run -p garim-vcam --example section_host -- 20` feeds neutral
//! frames for the seconds given (10 when none).
//!
//! `cargo run -p garim-vcam --example section_host -- --pattern 600` feeds
//! exactly that many frames of the pattern the filter's probe reads back
//! (`platform/windows/probe/sink.h`): a field of one colour whose Cb and Cr
//! lie far apart, with the frame's index (16 bits) as 16 blocks of 64x64
//! pixels in a row at the top left, bit 15 leftmost, black for 0 and white
//! for 1. The pattern goes through `compose` with a test cover, the one way
//! chosen pixels reach an `OutputFrame`.
//!
//! `--expect <max>,<last> --within <seconds>`, after either form, ends the
//! run as soon as the watch's count has been `max` (and never more) and
//! then `last`, feeding or not; when that has not happened within the
//! seconds given (counted from the start) it fails. The filter's graph
//! tests use it to see readers counted and let go. `--expect 0,0` is
//! refused: the watch's first scan meets it at once. The count changes
//! only at the watch's scans, about once a second, while the example
//! looks every frame, so `max` and `last` cannot show a record that was
//! freed and claimed again between two scans.
//!
//! It feeds under the product's names, so it checks that Garim Camera's
//! filter is registered (ADR-0021) as the host does. After feeding it
//! prints `session=<state>`, the transport's session before it stops
//! (`Owner` once a frame was sent). At exit it prints
//! `readers max=<n> last=<n|unknown> held=<bool> frees=<n|unknown>`: the
//! largest count the watch reported, the last one, whether another
//! program held the table's names, and how many records the watch's scans
//! freed (a reader whose heartbeat stood still; a reader that pauses or
//! stops clears its own record and is not counted here). Gives up with
//! exit status 1 after ten seconds of `WaitForDevice`, printing
//! `section_host: Garim Camera is not installed` when the filter was not
//! registered for those ten seconds and a line about the held names
//! otherwise, or on any other failure, with one line saying which; prints
//! counts and states only.

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::io::Write;
    let mut err = std::io::stderr();
    let mut watching = host::Watching::new(garim_vcam::system_reader_watch());
    let result = host::run(&mut watching);
    let _ = writeln!(std::io::stdout(), "section_host: {}", watching.line());
    match result {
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

    use garim_core::test_support::fake_plan;
    use garim_core::{
        CaptureGeneration, CaptureTime, Cover, CoverInput, FrameBuffer, FrameMut, FrameSize,
        OutputFrame, PixelFormat, PolicyConfig, PolicyOutput, Recovery, StageError, compose,
    };
    use garim_vcam::fake::reader_watch_frees;
    use garim_vcam::{
        ReaderCount, ReaderWatch, SectionCamera, SendOutcome, SessionState, VirtualCamera,
    };

    const FRAME_INTERVAL: Duration = Duration::from_micros(33_333);
    const START_BOUND: Duration = Duration::from_secs(10);
    /// The longest run asked for: a day.
    const MOST_SECONDS: u64 = 86_400;
    /// The most pattern frames asked for: about 55 minutes.
    const MOST_FRAMES: u64 = 100_000;
    const NOT_INSTALLED: &str = "Garim Camera is not installed";
    const USAGE: &str = "usage: section_host [seconds, 1 to 86400; 10 when none] | --pattern <frames, 1 to 100000> [--expect <max>,<last> --within <seconds, 1 to 86400>]";

    /// The pattern's field, BGRA; `kPatternBgra` in the probe's sink.
    const FIELD: [u8; 4] = [0xE0, 0x30, 0x20, 0xFF];
    /// Side of one index block in pixels; `kPatternBlock`.
    const BLOCK: usize = 64;
    /// Blocks in the row; `kPatternBits`.
    const BITS: usize = 16;

    enum Mode {
        Neutral { seconds: u64 },
        Pattern { frames: u64 },
    }

    /// The count `--expect` waits for, and until when.
    #[derive(Clone, Copy)]
    struct Expect {
        max: u32,
        last: u32,
        deadline: Instant,
    }

    fn usage() -> String {
        String::from(USAGE)
    }

    fn number(text: Option<String>, most: u64) -> Result<u64, String> {
        let value = text
            .ok_or_else(usage)?
            .parse::<u64>()
            .map_err(|_| usage())?;
        if (1..=most).contains(&value) {
            Ok(value)
        } else {
            Err(usage())
        }
    }

    fn args() -> Result<(Mode, Option<Expect>), String> {
        let started = Instant::now();
        let mut args = std::env::args().skip(1).peekable();
        let mode = match args.peek().map(String::as_str) {
            None | Some("--expect") => Mode::Neutral { seconds: 10 },
            Some("--pattern") => {
                args.next();
                Mode::Pattern {
                    frames: number(args.next(), MOST_FRAMES)?,
                }
            }
            Some(_) => Mode::Neutral {
                seconds: number(args.next(), MOST_SECONDS)?,
            },
        };
        let expect = match args.next() {
            None => None,
            Some(flag) if flag == "--expect" => {
                let pair = args.next().ok_or_else(usage)?;
                let (max, last) = pair.split_once(',').ok_or_else(usage)?;
                let max = max.parse::<u32>().map_err(|_| usage())?;
                let last = last.parse::<u32>().map_err(|_| usage())?;
                if (max, last) == (0, 0) {
                    return Err(usage());
                }
                if args.next().as_deref() != Some("--within") {
                    return Err(usage());
                }
                let within = number(args.next(), MOST_SECONDS)?;
                let deadline = started + Duration::from_secs(within);
                Some(Expect {
                    max,
                    last,
                    deadline,
                })
            }
            Some(_) => return Err(usage()),
        };
        if args.next().is_some() {
            return Err(usage());
        }
        Ok((mode, expect))
    }

    /// What the process's reader watch has reported, and the expectation.
    pub(super) struct Watching {
        watch: Option<ReaderWatch>,
        max: u32,
        last: ReaderCount,
        /// The count has been `expect.max`.
        reached_max: bool,
        expect: Option<Expect>,
    }

    impl Watching {
        pub(super) fn new(watch: Option<ReaderWatch>) -> Watching {
            Watching {
                watch,
                max: 0,
                last: ReaderCount::Unknown,
                reached_max: false,
                expect: None,
            }
        }

        fn look(&mut self) {
            self.last = self
                .watch
                .as_ref()
                .map_or(ReaderCount::Unknown, ReaderWatch::readers);
            if let ReaderCount::Known(count) = self.last {
                self.max = self.max.max(count);
                if self.expect.is_some_and(|expect| count == expect.max) {
                    self.reached_max = true;
                }
            }
        }

        /// Whether the run may end: the expectation met. `Err` once its
        /// deadline has passed unmet.
        fn done(&mut self) -> Result<bool, String> {
            self.look();
            let Some(expect) = self.expect else {
                return Ok(false);
            };
            let met = self.reached_max
                && self.max == expect.max
                && self.last == ReaderCount::Known(expect.last);
            if !met && Instant::now() >= expect.deadline {
                return Err(format!(
                    "the reader count was not {} then {} in time",
                    expect.max, expect.last
                ));
            }
            Ok(met)
        }

        pub(super) fn line(&self) -> String {
            let last = match self.last {
                ReaderCount::Known(count) => count.to_string(),
                ReaderCount::Unknown => String::from("unknown"),
            };
            let held = self.watch.as_ref().is_some_and(ReaderWatch::held);
            let frees = self
                .watch
                .as_ref()
                .and_then(reader_watch_frees)
                .map_or_else(|| String::from("unknown"), |n| n.to_string());
            format!(
                "readers max={} last={last} held={held} frees={frees}",
                self.max
            )
        }
    }

    /// Feeds as asked, then waits for the expectation if one is given and
    /// not yet met; the number of frames sent, or why not.
    pub(super) fn run(watching: &mut Watching) -> Result<u64, String> {
        let (mode, expect) = args()?;
        watching.expect = expect;
        let size = FrameSize::new(1280, 720).map_err(|error| format!("{error:?}"))?;
        let mut camera = SectionCamera::new(size).map_err(|error| format!("new: {error:?}"))?;
        start(&mut camera)?;
        let sent = match mode {
            Mode::Neutral { seconds } => feed_neutral(&mut camera, seconds, watching)?,
            Mode::Pattern { frames } => feed_pattern(&mut camera, size, frames, watching)?,
        };
        let session = camera.signals().session();
        camera.stop();
        {
            use std::io::Write;
            let _ = writeln!(std::io::stdout(), "section_host: session={session:?}");
        }
        if watching.expect.is_some() {
            while !watching.done()? {
                std::thread::sleep(FRAME_INTERVAL);
            }
        }
        Ok(sent)
    }

    fn sent(outcome: Result<SendOutcome, StageError>) -> Result<(), String> {
        match outcome {
            Ok(SendOutcome::Sent) => Ok(()),
            other => Err(format!("send: {other:?}")),
        }
    }

    fn feed_neutral(
        camera: &mut SectionCamera,
        seconds: u64,
        watching: &mut Watching,
    ) -> Result<u64, String> {
        let end = Instant::now() + Duration::from_secs(seconds);
        let mut count = 0;
        while Instant::now() < end && !watching.done()? {
            sent(camera.send_with(|loan| {
                let id = loan.id();
                OutputFrame::neutral(loan).publish(id).ok()
            }))?;
            count += 1;
            std::thread::sleep(FRAME_INTERVAL);
        }
        Ok(count)
    }

    /// Exactly `frames` pattern frames, the index counting from 0, paced by
    /// a deadline so the rate stays 30 a second.
    fn feed_pattern(
        camera: &mut SectionCamera,
        size: FrameSize,
        frames: u64,
        watching: &mut Watching,
    ) -> Result<u64, String> {
        // One input frame and one plan for it, kept for the whole run: the
        // plan always matches its frame, so `compose` calls the cover.
        let input = FrameBuffer::new(PixelFormat::Bgra8, size)
            .map_err(|error| format!("input: {error:?}"))?;
        let frame = input.frame(
            CaptureGeneration::next(),
            0,
            CaptureTime::from_duration(Duration::ZERO),
        );
        let plan = fake_plan(frame.stamp(), PolicyOutput::NoPerson, &[]);
        let config = PolicyConfig::default();
        let mut cover = Pattern::new(size.width() as usize);
        let mut deadline = Instant::now();
        for index in 0..frames {
            if watching.done()? {
                return Ok(index);
            }
            // The index is 16 bits on screen; it wraps after 65536 frames.
            cover.set_index((index & 0xFFFF) as u16);
            sent(camera.send_with(|loan| {
                let id = loan.id();
                compose(frame, &plan, &config, &mut cover, loan)
                    .publish(id)
                    .ok()
            }))?;
            deadline += FRAME_INTERVAL;
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()));
        }
        Ok(frames)
    }

    /// The test cover that draws the pattern over the whole frame, from
    /// two rows made once per index, so a debug build keeps 30 a second.
    struct Pattern {
        field: Vec<u8>,
        blocks: Vec<u8>,
    }

    impl Pattern {
        fn new(width: usize) -> Pattern {
            Pattern {
                field: FIELD.repeat(width),
                blocks: FIELD.repeat(width),
            }
        }

        fn set_index(&mut self, index: u16) {
            for (x, pixel) in self.blocks.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let bit = x / BLOCK;
                let colour = if bit >= BITS {
                    FIELD
                } else if index & (0x8000 >> bit) != 0 {
                    [0xFF, 0xFF, 0xFF, 0xFF]
                } else {
                    [0x00, 0x00, 0x00, 0xFF]
                };
                *pixel = colour;
            }
        }
    }

    impl Cover for Pattern {
        fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
            let (bytes, stride) = out.plane_mut();
            for (y, row) in bytes.chunks_mut(stride).enumerate() {
                // Stride padding, if any, is written too (the cover's
                // contract).
                row.fill(0xFF);
                let source = if y < BLOCK { &self.blocks } else { &self.field };
                let len = source.len().min(row.len());
                if let (Some(to), Some(from)) = (row.get_mut(..len), source.get(..len)) {
                    to.copy_from_slice(from);
                }
            }
            Ok(())
        }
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
                        if camera.signals().session() == SessionState::DriverAbsent {
                            return Err(String::from(NOT_INSTALLED));
                        }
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
