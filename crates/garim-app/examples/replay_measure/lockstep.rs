// SPDX-License-Identifier: GPL-3.0-or-later
//! The lockstep mode (`--lockstep`): every clip frame goes through the real
//! pipeline stamped with its recorded time on a clock the tool drives, and
//! the next frame is delivered only once the tool's reader has finished the
//! row of the one before (or a stage's wrapper saw a panic).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use garim_app::pipeline::{Clock, Limits, StatusHandle};
use garim_capture::fake::FakeCamera as CaptureCamera;
use garim_capture::{ColourRange, Plane, SourcePicture, SourcePlanes};
use garim_core::{CaptureTime, FrameSize};

use crate::args::{HEIGHT, WIDTH};
use crate::rows::Feed;
use crate::tag;

/// The output limit in lockstep. While the output thread holds nothing it
/// may send again it waits this long in real time and then sends a "no
/// pair in time" neutral frame, which forgets the mask poses; a slow stage
/// between two lockstep frames would then change the frames measured. Every
/// use of the limit in capture time compares an age since capture, which is
/// 0 in lockstep (the clock stands at the stamp of the frame in flight), so
/// an hour changes no decision and only keeps that timer from firing.
pub(crate) const LOCKSTEP_OUTPUT_LIMIT: Duration = Duration::from_secs(3600);

/// The limits of a lockstep run: the product's capture timeout (the gap
/// rule's and the back-offs' bound in capture time) and
/// [`LOCKSTEP_OUTPUT_LIMIT`].
pub(crate) fn lockstep_limits() -> Limits {
    Limits {
        capture_timeout: crate::LIMITS.capture_timeout,
        output_limit: LOCKSTEP_OUTPUT_LIMIT,
    }
}

/// The counts that tell the feeder a delivered frame is finished.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Snapshot {
    /// Rows the reader has finished (record read, status copied, export
    /// queued).
    pub(crate) rows_read: u64,
    /// Detect or landmark calls that panicked.
    pub(crate) inference_panics: u64,
    /// Gate calls that panicked.
    pub(crate) gate_panics: u64,
    /// Cover calls that panicked.
    pub(crate) cover_panics: u64,
}

/// Whether the frame delivered when the counts were `before` is finished
/// at `now`: its row was read, or a stage panicked on it (no pair is put
/// for a frame whose inference panicked, and nothing is sent for a pair
/// whose cover panicked).
pub(crate) fn completed(before: Snapshot, now: Snapshot) -> bool {
    now.rows_read > before.rows_read
        || now.inference_panics > before.inference_panics
        || now.gate_panics > before.gate_panics
        || now.cover_panics > before.cover_panics
}

/// The counts, with the condition variable the feeder waits on, and the
/// flag a stalled run sets before it stops the pipeline.
#[derive(Default)]
pub(crate) struct Signals {
    counts: Mutex<Snapshot>,
    changed: Condvar,
    stalled: AtomicBool,
}

impl Signals {
    pub(crate) fn snapshot(&self) -> Snapshot {
        *crate::locked(&self.counts)
    }

    /// Adds one to the count `count` picks and wakes the feeder.
    pub(crate) fn bump(&self, count: fn(&mut Snapshot) -> &mut u64) {
        *count(&mut crate::locked(&self.counts)) += 1;
        self.changed.notify_all();
    }

    /// Marks the run stalled, which releases a stage waiting in
    /// [`Signals::wait_stalled`]; set before the pipeline is stopped.
    pub(crate) fn stall(&self) {
        let _counts = crate::locked(&self.counts);
        self.stalled.store(true, Ordering::SeqCst);
        self.changed.notify_all();
    }

    /// Blocks until [`Signals::stall`] was called: for a test's stage that
    /// must not return before the run has declared its stall.
    #[cfg(test)]
    pub(crate) fn wait_stalled(&self) {
        let counts = crate::locked(&self.counts);
        let _counts = self
            .changed
            .wait_while(counts, |_| !self.stalled.load(Ordering::SeqCst))
            .unwrap_or_else(std::sync::PoisonError::into_inner);
    }
}

/// Bumps its count when dropped during a panic's unwind: held by a stage
/// wrapper across the call, so a stage that panics finishes its frame for
/// the feeder without a row.
pub(crate) struct OnPanic<'a> {
    pub(crate) signals: &'a Signals,
    pub(crate) count: fn(&mut Snapshot) -> &mut u64,
}

impl Drop for OnPanic<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.signals.bump(self.count);
        }
    }
}

/// The guard passed with no completion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stalled;

/// Waits until the frame delivered at `before` is [`completed`], or
/// `guard` passes.
pub(crate) fn wait_completion(
    signals: &Signals,
    before: Snapshot,
    guard: Duration,
) -> Result<(), Stalled> {
    let counts = crate::locked(&signals.counts);
    let (now, _) = signals
        .changed
        .wait_timeout_while(counts, guard, |now| !completed(before, *now))
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if completed(before, *now) {
        Ok(())
    } else {
        Err(Stalled)
    }
}

/// The wait for the start-up row and, in the tool, for each frame. The
/// tool's own choice, with no outside rule to follow: a frame of this
/// pipeline takes well under a second on the reference machine and a few
/// seconds in a debug build under load; 60 s is twenty times that, and a
/// stall ends the run as not valid, so a guard too short costs a re-run,
/// not a wrong number. (cargo-nextest's default reports a test as slow,
/// without ending it, after the same 60 s.)
pub(crate) const GUARD: Duration = Duration::from_secs(60);

/// The loop's real wait for a frame in lockstep: far above any feeder's
/// step, so no capture timeout comes from the wait; the wait is woken by a
/// delivery, or by the capture's close at the end.
pub(crate) const LOCKSTEP_FRAME_WAIT: Duration = Duration::from_secs(30);

/// Where the clock stands before the first frame; frame `i` is stamped
/// this plus its recorded offset. Well away from zero, as the product's
/// capture times are.
pub(crate) const LOCKSTEP_BASE: Duration = Duration::from_secs(3600);

/// Why a lockstep run ended before its last frame; the run is not valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LockstepEnd {
    /// No completion within the guard: after delivering clip frame `n`,
    /// or (`None`) before the start-up row.
    Stalled(Option<usize>),
    /// The capture pool dropped clip frame `n`.
    Dropped(usize),
}

impl LockstepEnd {
    /// Fixed words and a frame number.
    pub(crate) fn words(self) -> String {
        match self {
            LockstepEnd::Stalled(Some(frame)) => format!("lockstep stalled at clip frame {frame}"),
            LockstepEnd::Stalled(None) => "lockstep stalled before the start-up row".to_owned(),
            LockstepEnd::Dropped(frame) => {
                format!("lockstep: the capture dropped clip frame {frame}")
            }
        }
    }
}

/// The lockstep clock: nanoseconds the pipeline reads as its capture
/// time, set by the feeder before each delivery and never read from the
/// wall clock.
pub(crate) fn clock_of(nanos: &Arc<AtomicU64>) -> Clock {
    let nanos = Arc::clone(nanos);
    Arc::new(move || CaptureTime::from_duration(Duration::from_nanos(nanos.load(Ordering::SeqCst))))
}

pub(crate) fn nanos_of(duration: Duration) -> u64 {
    u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX)
}

/// Delivers every replayed frame stamped with `LOCKSTEP_BASE` plus its
/// recorded offset, each once the frame before is finished.
pub(crate) struct LockstepFeeder {
    pub(crate) camera: CaptureCamera,
    pub(crate) clip: crate::Clip,
    pub(crate) start_at: usize,
    pub(crate) offsets: Vec<Duration>,
    pub(crate) size: FrameSize,
    /// The clock's nanoseconds, already at `LOCKSTEP_BASE`.
    pub(crate) clock: Arc<AtomicU64>,
    /// The wait for each frame's completion ([`GUARD`] in the tool).
    pub(crate) guard: Duration,
    pub(crate) signals: Arc<Signals>,
    pub(crate) status: StatusHandle,
}

impl LockstepFeeder {
    /// Runs the clip; a stall or a drop ends it early, in `feed`.
    pub(crate) fn run(mut self) -> crate::Fed {
        let mut delivered = vec![0; self.clip.frames];
        let mut feed = Feed::default();
        let mut pixels = Vec::with_capacity(crate::FRAME_BYTES);
        // The start-up row, sent before any frame, is no frame's row.
        if wait_completion(&self.signals, Snapshot::default(), GUARD).is_err() {
            feed.lockstep_end = Some(LockstepEnd::Stalled(None));
        }
        for chosen in 0..self.offsets.len() {
            if feed.lockstep_end.is_some() {
                break;
            }
            let index = self.start_at + chosen;
            let readable = (self.clip.read)(index, &mut pixels).is_ok();
            let Some(tag) = u16::try_from(index).ok().filter(|_| readable) else {
                feed.unreadable += 1;
                continue;
            };
            tag::write_tags(&mut pixels, WIDTH as usize, HEIGHT as usize, tag);
            let offset = self.offsets[chosen];
            feed.lockstep_end = self.step(&pixels, index, offset);
            crate::record_delivery(
                &mut feed,
                &mut delivered,
                index,
                offset,
                Duration::ZERO,
                None,
            );
        }
        feed.timeouts_at_last_delivery =
            (feed.delivered > 0).then(|| self.status.status().capture_timeouts);
        crate::Fed {
            camera: Some(self.camera),
            pool_dropped: 0,
            delivered,
            feed,
            offsets: self.offsets,
        }
    }

    /// Sets the clock to frame `index`'s stamp, delivers it stamped with
    /// the same value, and waits for its completion.
    fn step(&mut self, pixels: &[u8], index: usize, offset: Duration) -> Option<LockstepEnd> {
        let stamp = LOCKSTEP_BASE + offset;
        let picture = SourcePicture {
            size: self.size,
            planes: SourcePlanes::Bgra(Plane {
                bytes: pixels,
                stride: WIDTH as usize * 4,
            }),
            range: ColourRange::Full,
            matrix: None,
        };
        let before = self.signals.snapshot();
        self.clock.store(nanos_of(stamp), Ordering::SeqCst);
        self.camera
            .deliver(&picture, CaptureTime::from_duration(stamp));
        if self.camera.dropped_frames() > 0 {
            return Some(LockstepEnd::Dropped(index));
        }
        wait_completion(&self.signals, before, self.guard)
            .err()
            .map(|Stalled| LockstepEnd::Stalled(Some(index)))
    }
}

/// The report of a lockstep run: `text` as the paced report prints it,
/// with the mode and its limits named after the first header line, and
/// every value that is about real time printed `-`. `gaps` is
/// [`clip_gaps`]'s count.
pub(crate) fn lockstep_report(text: &str, gaps: usize) -> String {
    let mut out = String::with_capacity(text.len() + 1024);
    for line in text.lines() {
        out.push_str(&lockstep_line(line));
        out.push('\n');
        if line == "# replay_measure" {
            out.push_str(&mode_lines(gaps));
        }
    }
    out
}

/// What a lockstep header says of the mode, after its first line.
fn mode_lines(gaps: usize) -> String {
    format!(
        "# mode lockstep\n\
         # lockstep: each clip frame is stamped with its recorded time on the tool's clock and the next is \
         delivered once the reader has finished the row of the one before (or a stage panicked on it): the rule on \
         every frame, what the product decides on a machine that never falls behind; a paced run measures what a \
         given machine does\n\
         # lockstep: seen_ms, age_ms, the f lines' delivered ms and the stand lines' times are on the tool's clock, \
         which stands at the delivered frame's recorded time until the next delivery; the capture is closed after \
         the last row, so no tail after the last frame is sent\n\
         # late pairs, hold bound, output limit: not exercised in lockstep\n\
         # clip gaps longer than the capture timeout: {gaps} (not replayed as capture timeouts)\n"
    )
}

/// `line` with what is about real time printed `-`.
fn lockstep_line(line: &str) -> String {
    if line.starts_with("# end wait:") {
        return "# end wait: none in lockstep".to_owned();
    }
    if line.starts_with("# load check:") {
        return "# load check: not applicable in lockstep".to_owned();
    }
    if line.starts_with("# feed:")
        && let Some((head, _)) = line.split_once(", late max")
    {
        return format!("{head}, late -");
    }
    if line.starts_with("f\t") {
        // f <frame> <delivered ms> <late ms> ...: only lateness is real time.
        let mut fields: Vec<&str> = line.split('\t').collect();
        if let Some(late) = fields.get_mut(3) {
            *late = "-";
        }
        return fields.join("\t");
    }
    line.to_owned()
}

/// The gaps between consecutive replayed frames longer than `timeout`.
pub(crate) fn clip_gaps(offsets: &[Duration], timeout: Duration) -> usize {
    offsets
        .windows(2)
        .filter(|pair| pair[1].saturating_sub(pair[0]) > timeout)
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACED_TEXT: &str = "# replay_measure\n\
        # clip: 3 frames, start at 0, fps 30\n\
        # end wait: 433.0 ms\n\
        # columns: send seen_ms kind\n\
        0\t0.0\tneutral\n\
        f\t0\t0.0\t1.5\t1\t0\t0\t1\n\
        t\t40.0\n\
        # feed: delivered 3, skipped 0, unreadable 0, late max 1.5 ms, late mean 1.0 ms, late over a frame period 0\n\
        # load check: fed late by 1.0 ms on average (max 1.5 ms), 0 of 3 delivered frames never reached the detector\n\
        # valid\n";

    #[test]
    fn the_header_names_the_mode() {
        let text = lockstep_report(PACED_TEXT, 2);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "# replay_measure");
        assert_eq!(lines[1], "# mode lockstep");
        assert!(
            lines.contains(&"# late pairs, hold bound, output limit: not exercised in lockstep")
        );
        assert!(lines.contains(
            &"# clip gaps longer than the capture timeout: 2 (not replayed as capture timeouts)"
        ));
        assert!(
            !PACED_TEXT.contains("# mode"),
            "the paced report is unchanged"
        );
    }

    #[test]
    fn lockstep_prints_no_real_time_columns() {
        let text = lockstep_report(PACED_TEXT, 0);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.contains(&"# end wait: none in lockstep"));
        // The delivery time is the frame's recorded time: kept; late is real.
        assert!(lines.contains(&"f\t0\t0.0\t-\t1\t0\t0\t1"));
        assert!(lines.contains(&"# feed: delivered 3, skipped 0, unreadable 0, late -"));
        assert!(lines.contains(&"# load check: not applicable in lockstep"));
        // Rows and t lines carry the tool's clock, not real time: kept.
        assert!(lines.contains(&"0\t0.0\tneutral"));
        assert!(lines.contains(&"t\t40.0"));
        assert_eq!(lines.last(), Some(&"# valid"));
    }

    #[test]
    fn clip_gaps_counts_the_gaps_longer_than_the_timeout() {
        let ms = Duration::from_millis;
        let offsets = [ms(0), ms(33), ms(201), ms(367), ms(368)];
        assert_eq!(clip_gaps(&offsets, ms(167)), 1);
        assert_eq!(clip_gaps(&[], ms(167)), 0);
    }

    #[test]
    fn completed_when_a_row_was_read_or_a_stage_panicked() {
        let before = Snapshot {
            rows_read: 3,
            inference_panics: 1,
            gate_panics: 1,
            cover_panics: 1,
        };
        assert!(!completed(before, before));
        let causes: [fn(&mut Snapshot); 4] = [
            |s| s.rows_read += 1,
            |s| s.inference_panics += 1,
            |s| s.gate_panics += 1,
            |s| s.cover_panics += 1,
        ];
        for cause in causes {
            let mut now = before;
            cause(&mut now);
            assert!(completed(before, now), "{now:?}");
        }
    }

    #[test]
    fn wait_completion_with_zero_guard_reports_stalled() {
        let signals = Signals::default();
        let before = signals.snapshot();
        assert_eq!(
            wait_completion(&signals, before, Duration::ZERO),
            Err(Stalled)
        );
    }

    #[test]
    fn lockstep_limits_are_an_hour_and_pass_the_start_check() {
        let limits = lockstep_limits();
        assert_eq!(limits.output_limit, LOCKSTEP_OUTPUT_LIMIT);
        assert_eq!(LOCKSTEP_OUTPUT_LIMIT, Duration::from_secs(3600));
        assert_eq!(limits.capture_timeout, crate::LIMITS.capture_timeout);
        assert!(limits.capture_timeout < limits.output_limit);
        // The output thread's resend timer stays far above any wait of the
        // feeder, so no frame is sent again between two lockstep frames.
        assert!(limits.refresh() > Duration::from_secs(60) * 10);
    }
}

/// Lockstep runs through the real pipeline with scripted stages of the
/// tool's own: the pipeline tests' harness reads a frame number from a
/// pixel this tool's corner tag overwrites, so its scripted stages would
/// see every frame as frame 0. The stages read the tool's tag instead.
#[cfg(test)]
mod runs {
    use std::sync::atomic::AtomicI64;

    use garim_app::pipeline::Detect;
    use garim_app::settings::UserSettings;
    use garim_core::{
        Cover, CoverInput, FaceLandmarks, Frame, FrameMut, LandmarkPoint, PixelRect, PolicyOutput,
        Recovery, Stage, StageError,
    };
    use garim_vision::Detection;

    use super::*;
    use crate::{Clip, Measured, Replay, Stages, args, plan, replay_with};

    /// What the scripted detector does on one clip frame.
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Step {
        Face,
        Nothing,
        Panic,
        /// Waits until the run declares its stall, then finds nothing.
        Block,
    }

    type Script = Arc<dyn Fn(u16) -> Step + Send + Sync>;

    struct ScriptedDetector {
        script: Script,
        signals: Arc<Signals>,
        seen: Arc<Mutex<Vec<u16>>>,
        /// Detectors built and not yet dropped.
        alive: Arc<AtomicI64>,
        out: Vec<Detection>,
    }

    fn face() -> Detection {
        let centre = LandmarkPoint { x: 640, y: 360 };
        let points = FaceLandmarks {
            right_eye: centre,
            left_eye: centre,
            nose_tip: centre,
            mouth_right: centre,
            mouth_left: centre,
        };
        let rect = PixelRect {
            x: 540,
            y: 260,
            width: 200,
            height: 200,
        };
        Detection::new(rect, 0.9, points).unwrap()
    }

    impl Detect for ScriptedDetector {
        fn detect(&mut self, frame: &Frame<'_>) -> Result<&[Detection], StageError> {
            let index = plan::index_of(frame).unwrap();
            crate::locked(&self.seen).push(index);
            self.out.clear();
            match (self.script)(index) {
                Step::Face => self.out.push(face()),
                Step::Nothing => {}
                Step::Panic => panic!("scripted detect panic"),
                Step::Block => self.signals.wait_stalled(),
            }
            Ok(&self.out)
        }
    }

    impl Drop for ScriptedDetector {
        fn drop(&mut self) {
            self.alive.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// Copies the camera picture, so the corner tags read in every row;
    /// panics on the plan for clip frame `panic_at`.
    struct CopyingCover {
        panic_at: Option<u16>,
    }

    impl Cover for CopyingCover {
        fn cover(
            &mut self,
            input: &CoverInput<'_>,
            mut out: FrameMut<'_>,
        ) -> Result<(), StageError> {
            let frame = input.frame();
            if plan::index_of(&frame).is_some_and(|index| Some(index) == self.panic_at) {
                panic!("scripted cover panic");
            }
            for y in 0..frame.size().height() {
                if let (Some(from), Some(to)) = (frame.row(y), out.row_mut(y)) {
                    to.copy_from_slice(from);
                }
            }
            Ok(())
        }
    }

    /// One scripted run's set-up.
    struct Scripted {
        offsets_ms: Vec<u64>,
        script: Script,
        cover_panic_at: Option<u16>,
        guard: Duration,
    }

    impl Scripted {
        fn every(frames: u64, step: Step) -> Scripted {
            Scripted {
                offsets_ms: (0..frames).map(|i| i * 33).collect(),
                script: Arc::new(move |_| step),
                cover_panic_at: None,
                guard: GUARD,
            }
        }
    }

    /// What a run left, with the frames the detector saw in order, and
    /// the detectors built and not dropped when the run returned (a
    /// detector a detached inference thread still holds is one).
    struct Ran {
        measured: Measured,
        seen: Vec<u16>,
        detectors_alive: i64,
    }

    fn lockstep_options() -> args::Options {
        let words =
            "--onnxruntime /o --model m --landmarks l --size 1280x720 --fps 30 --lockstep a";
        let words: Vec<String> = words.split(' ').map(str::to_owned).collect();
        args::parse_args(&words).unwrap()
    }

    /// Grey 1280x720 BGRA frames; the feeder writes each one's tag.
    fn grey_clip(frames: usize) -> Clip {
        Clip {
            frames,
            read: Box::new(|_, pixels| {
                pixels.clear();
                pixels.resize(crate::FRAME_BYTES, 0x80);
                Ok(())
            }),
        }
    }

    fn run(setup: Scripted) -> Ran {
        let signals: Arc<Signals> = Arc::default();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let alive = Arc::new(AtomicI64::new(0));
        let detector = {
            let (signals, seen, alive) =
                (Arc::clone(&signals), Arc::clone(&seen), Arc::clone(&alive));
            let script = setup.script;
            move || {
                alive.fetch_add(1, Ordering::SeqCst);
                Ok(ScriptedDetector {
                    script: Arc::clone(&script),
                    signals: Arc::clone(&signals),
                    seen: Arc::clone(&seen),
                    alive: Arc::clone(&alive),
                    out: Vec::new(),
                })
            }
        };
        let never = StageError {
            stage: Stage::Pose,
            recovery: Recovery::Fatal,
        };
        let cover_panic_at = setup.cover_panic_at;
        let replay = Replay {
            clip: grey_clip(setup.offsets_ms.len()),
            offsets: setup
                .offsets_ms
                .iter()
                .map(|ms| Duration::from_millis(*ms))
                .collect(),
            stages: Stages {
                detector,
                // The product's default settings keep the hold off: the
                // landmarker is never asked for.
                landmarker: move || Err::<garim_vision::Landmarker, _>(never),
                cover: move |_| {
                    Ok(CopyingCover {
                        panic_at: cover_panic_at,
                    })
                },
            },
            settings: UserSettings::default().pipeline(false),
            signals,
            guard: setup.guard,
        };
        let Ok(measured) = replay_with(&lockstep_options(), replay, None) else {
            panic!("the replay did not run");
        };
        Ran {
            measured,
            seen: crate::locked(&seen).clone(),
            detectors_alive: alive.load(Ordering::SeqCst),
        }
    }

    fn policies(ran: &Ran) -> Vec<Option<PolicyOutput>> {
        let records = &ran.measured.readings.records;
        records
            .iter()
            .map(|record| record.as_ref().map(|read| read.policy))
            .collect()
    }

    /// The report's lines that are not header or totals lines.
    fn rows_of(ran: &Ran) -> Vec<String> {
        let text = crate::report(&lockstep_options(), ran.seen.len(), &ran.measured);
        text.lines()
            .filter(|line| !line.starts_with('#'))
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn lockstep_delivers_every_frame_once_in_order() {
        let ran = run(Scripted::every(12, Step::Face));
        assert_eq!(ran.seen, (0..12).collect::<Vec<u16>>());
        assert_eq!(ran.measured.feed.delivered, 12);
        assert_eq!(ran.measured.feed.lockstep_end, None);
    }

    #[test]
    fn lockstep_end_sends_nothing_after_the_last_frame() {
        let ran = run(Scripted::every(7, Step::Face));
        // The start-up frame, then one row per frame.
        assert_eq!(ran.measured.readings.records.len(), 1 + 7);
        assert_eq!(ran.measured.status.sent, 1 + 7);
    }

    /// A face on four frames, a faceless frame 200 ms after the last of
    /// them (inside `PolicyConfig::default`'s grace period of 500 ms), and
    /// a faceless frame 2 s after that (past the grace period and the
    /// tracker's lost-track buffer of 1 s, and with no capture silence, so
    /// the start-up window, one grace period from the run's first frame
    /// with tracks, is long over). All are delivered in far less real time
    /// than that: stamped with the wall clock, the last frame would still
    /// be held.
    #[test]
    fn lockstep_decisions_follow_clip_time() {
        let script: Script = Arc::new(|index| if index < 4 { Step::Face } else { Step::Nothing });
        let ran = run(Scripted {
            offsets_ms: vec![0, 33, 67, 100, 300, 2300],
            script,
            cover_panic_at: None,
            guard: GUARD,
        });
        let found = PolicyOutput::FaceNotFound(ran.measured.face_lost);
        let covered = Some(PolicyOutput::Covered);
        let expected = vec![
            Some(PolicyOutput::Neutral),
            covered,
            covered,
            covered,
            covered,
            Some(PolicyOutput::Holding),
            Some(found),
        ];
        assert_eq!(policies(&ran), expected);
    }

    #[test]
    fn lockstep_is_repeatable() {
        let script = || -> Script {
            Arc::new(|index| {
                if index % 5 < 3 {
                    Step::Face
                } else {
                    Step::Nothing
                }
            })
        };
        let setup = || Scripted {
            offsets_ms: (0..20).map(|i| i * 40).collect(),
            script: script(),
            cover_panic_at: None,
            guard: GUARD,
        };
        let first = rows_of(&run(setup()));
        assert_eq!(first.len(), 1 + 20);
        assert_eq!(first, rows_of(&run(setup())));
    }

    #[test]
    fn lockstep_completes_a_frame_whose_detect_panicked() {
        let script: Script = Arc::new(|index| if index == 2 { Step::Panic } else { Step::Face });
        let ran = run(Scripted {
            script,
            ..Scripted::every(5, Step::Face)
        });
        assert_eq!(ran.measured.feed.lockstep_end, None);
        assert_eq!(ran.measured.feed.delivered, 5);
        // No pair is put for the frame whose inference panicked.
        assert_eq!(ran.measured.readings.records.len(), 1 + 4);
    }

    #[test]
    fn lockstep_completes_a_frame_whose_cover_panicked() {
        let ran = run(Scripted {
            cover_panic_at: Some(2),
            ..Scripted::every(5, Step::Face)
        });
        assert_eq!(ran.measured.feed.lockstep_end, None);
        assert_eq!(ran.measured.feed.delivered, 5);
        // Nothing is sent for the pair whose cover panicked.
        assert_eq!(ran.measured.readings.records.len(), 1 + 4);
    }

    #[test]
    fn lockstep_completes_neutral_plan_frames_at_start() {
        let ran = run(Scripted::every(5, Step::Nothing));
        assert_eq!(ran.measured.feed.lockstep_end, None);
        // With no face, each frame inside the start-up window is planned
        // neutral, and each is still sent.
        assert_eq!(policies(&ran), vec![Some(PolicyOutput::Neutral); 1 + 5]);
    }

    /// The stall's plumbing: the message, the verdict, the exit status and
    /// the threads' end. The wait's own logic is
    /// `wait_completion_with_zero_guard_reports_stalled`'s; a zero guard
    /// here waits no real time.
    #[test]
    fn lockstep_stall_guard_reports_and_fails() {
        let ran = run(Scripted {
            guard: Duration::ZERO,
            ..Scripted::every(3, Step::Block)
        });
        let end = LockstepEnd::Stalled(Some(0));
        assert_eq!(ran.measured.feed.lockstep_end, Some(end));
        assert_eq!(end.words(), "lockstep stalled at clip frame 0");
        let text = crate::report(&lockstep_options(), 3, &ran.measured);
        assert_eq!(
            text.lines().last(),
            Some("# NOT VALID: lockstep stalled at clip frame 0")
        );
        assert_eq!(crate::Failure::Lockstep(end).exit_status(), 5);
        // Every detector built was let go before the run returned: the
        // inference thread ended and was not left behind in a stage.
        assert_eq!(ran.detectors_alive, 0);
    }

    /// Delivering a frame as soon as the camera recorded the one before
    /// could move the status before the reader copied it for that row; a
    /// row's exact copy (`sent == n + 1`) is what gives it its
    /// cover-blurred word.
    #[test]
    fn completion_waits_for_the_readers_row_not_the_cameras_send() {
        let ran = run(Scripted::every(50, Step::Face));
        let records = &ran.measured.readings.records;
        // More rows than the ring holds (32): a record overwritten before
        // its read would be `None`.
        assert_eq!(records.len(), 1 + 50);
        for (send, record) in records.iter().enumerate() {
            let read = record
                .as_ref()
                .unwrap_or_else(|| panic!("row {send} was lost"));
            assert!(
                read.mask_blurred.is_some(),
                "row {send} had no exact status copy"
            );
        }
    }

    /// The paced mode measures the product's loop: it starts through the
    /// product's own entry, named once in the tool.
    #[test]
    fn the_paced_path_starts_through_pipeline_start() {
        let source = include_str!("main.rs").replace("\r\n", "\n");
        let code = |pattern: &str| {
            source
                .lines()
                .map(|line| line.split("//").next().unwrap_or(""))
                .filter(|code| code.contains(pattern))
                .count()
        };
        assert_eq!(code("Pipeline::start("), 1);
        assert_eq!(code("None => Pipeline::start("), 1);
    }
}
