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
    counts: Mutex<Counts>,
    changed: Condvar,
    stalled: AtomicBool,
    /// A test's hold on the reader before it reports a row.
    #[cfg(test)]
    hold: (Mutex<ReaderHold>, Condvar),
}

/// What the feeder's condition variable guards.
#[derive(Default)]
struct Counts {
    snapshot: Snapshot,
    /// The clip frame the feeder is blocked on, with its counts at the
    /// delivery: set by the feeder's wait while that frame is not
    /// finished, cleared when the wait returns. For a test to see where
    /// the feeder stands without waiting for time.
    #[cfg(test)]
    parked: Option<(usize, Snapshot)>,
}

/// Where a test holds the reader, and whether it got there.
#[cfg(test)]
#[derive(Default)]
struct ReaderHold {
    at: Option<u64>,
    reached: bool,
}

#[cfg(test)]
impl Signals {
    /// Makes the reader stop after reading row `row` and before reporting
    /// it, until [`Signals::release_reader`].
    pub(crate) fn hold_reader_at(&self, row: u64) {
        crate::locked(&self.hold.0).at = Some(row);
    }

    /// Called by the reader before it reports row `row`.
    pub(crate) fn reader_hold_point(&self, row: u64) {
        let mut hold = crate::locked(&self.hold.0);
        if hold.at != Some(row) {
            return;
        }
        hold.reached = true;
        self.hold.1.notify_all();
        let _hold = self
            .hold
            .1
            .wait_while(hold, |hold| hold.at == Some(row))
            .unwrap_or_else(std::sync::PoisonError::into_inner);
    }

    /// Blocks until the reader is held.
    pub(crate) fn wait_reader_held(&self) {
        let hold = crate::locked(&self.hold.0);
        let _hold = self
            .hold
            .1
            .wait_while(hold, |hold| !hold.reached)
            .unwrap_or_else(std::sync::PoisonError::into_inner);
    }

    pub(crate) fn release_reader(&self) {
        crate::locked(&self.hold.0).at = None;
        self.hold.1.notify_all();
    }

    /// Blocks until the feeder is blocked on a frame that is not finished,
    /// and returns that frame.
    pub(crate) fn wait_parked(&self) -> usize {
        let counts = crate::locked(&self.counts);
        let blocked = |counts: &Counts| {
            counts
                .parked
                .filter(|(_, before)| !completed(*before, counts.snapshot))
                .map(|(frame, _)| frame)
        };
        let counts = self
            .changed
            .wait_while(counts, |counts| blocked(counts).is_none())
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        blocked(&counts).unwrap_or(usize::MAX)
    }
}

impl Signals {
    pub(crate) fn snapshot(&self) -> Snapshot {
        crate::locked(&self.counts).snapshot
    }

    /// Adds one to the count `count` picks and wakes the feeder.
    pub(crate) fn bump(&self, count: fn(&mut Snapshot) -> &mut u64) {
        *count(&mut crate::locked(&self.counts).snapshot) += 1;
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
/// The signals are `None` in a paced run, which then pays one `Option`
/// check per call and nothing else.
pub(crate) struct OnPanic<'a> {
    pub(crate) signals: Option<&'a Signals>,
    pub(crate) count: fn(&mut Snapshot) -> &mut u64,
}

impl Drop for OnPanic<'_> {
    fn drop(&mut self) {
        if let Some(signals) = self.signals
            && std::thread::panicking()
        {
            signals.bump(self.count);
        }
    }
}

/// The guard passed with no completion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stalled;

/// Waits until clip frame `frame` (`None`: the start-up frame), delivered
/// at `before`, is [`completed`], or `guard` passes.
pub(crate) fn wait_completion(
    signals: &Signals,
    (frame, before): (Option<usize>, Snapshot),
    guard: Duration,
) -> Result<(), Stalled> {
    let counts = crate::locked(&signals.counts);
    let (counts, _) = signals
        .changed
        .wait_timeout_while(counts, guard, |counts| {
            let done = completed(before, counts.snapshot);
            #[cfg(test)]
            {
                counts.parked = frame.filter(|_| !done).map(|frame| (frame, before));
                signals.changed.notify_all();
            }
            !done
        })
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _ = frame;
    #[cfg(test)]
    let mut counts = counts;
    #[cfg(test)]
    {
        counts.parked = None;
    }
    if completed(before, counts.snapshot) {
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
        let mut feed = Feed {
            lockstep: true,
            ..Feed::default()
        };
        let mut pixels = Vec::with_capacity(crate::FRAME_BYTES);
        // The start-up row, sent before any frame, is no frame's row.
        if wait_completion(&self.signals, (None, Snapshot::default()), GUARD).is_err() {
            feed.lockstep_end = Some(LockstepEnd::Stalled(None));
        }
        for chosen in 0..self.offsets.len() {
            if feed.lockstep_end.is_some() || self.stage_stopped() {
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

    /// Whether a stage stopped the run (a fatal error, which ends it with
    /// exit 5 as in a paced run): no frame is delivered after it. After a
    /// fatal detect error the loop still finishes later frames, so this is
    /// not what keeps such a run from stalling; it ends the rows where the
    /// run stopped, and keeps a fatal error after which nothing more is
    /// sent from waiting out the guard.
    fn stage_stopped(&self) -> bool {
        let status = self.status.status();
        crate::keep_fatal(None, status.inference, status.output).is_some()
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
        wait_completion(&self.signals, (Some(index), before), self.guard)
            .err()
            .map(|Stalled| LockstepEnd::Stalled(Some(index)))
    }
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
            wait_completion(&signals, (Some(0), before), Duration::ZERO),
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

    use garim_app::pipeline::{Detect, segmenter_factory_or_none};
    use garim_app::settings::UserSettings;
    use garim_core::{
        Cover, CoverInput, FaceLandmarks, Frame, FrameMut, LandmarkPoint, PixelRect, PolicyOutput,
        Recovery, Stage, StageError,
    };
    use garim_vision::Detection;

    use super::*;
    use crate::{Clip, Measured, Replay, Stages, args, plan, replay_with};

    /// What the scripted detector does on one clip frame.
    #[derive(Clone, Copy)]
    enum Step {
        Face,
        Nothing,
        Panic,
        /// Waits until the run declares its stall, then finds nothing.
        Block,
        Fail(Recovery),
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
                Step::Fail(recovery) => {
                    return Err(StageError {
                        stage: Stage::Detect,
                        recovery,
                    });
                }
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
        /// The run's signals, so a test can hold the reader.
        signals: Arc<Signals>,
        /// The clip frames the detector was given, in order.
        seen: Arc<Mutex<Vec<u16>>>,
        /// Words added to the tool's arguments.
        words: &'static str,
    }

    impl Scripted {
        fn every(frames: u64, step: Step) -> Scripted {
            Scripted {
                offsets_ms: (0..frames).map(|i| i * 33).collect(),
                script: Arc::new(move |_| step),
                cover_panic_at: None,
                guard: GUARD,
                signals: Arc::default(),
                seen: Arc::default(),
                words: "",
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
        options: args::Options,
    }

    fn lockstep_options(words: &str) -> args::Options {
        let words = format!(
            "--onnxruntime /o --model m --landmarks l --size 1280x720 --fps 30 --lockstep {words} a"
        );
        let words: Vec<String> = words.split_whitespace().map(str::to_owned).collect();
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

    /// `settings` with the health-mask hold off. The product's default
    /// Mask style turns it on; these runs measure the lockstep feed, not
    /// the landmark stage, and their landmarker cannot be built.
    fn hold_off(mut settings: garim_app::pipeline::Settings) -> garim_app::pipeline::Settings {
        settings.render.mask_hold = false;
        settings
    }

    fn run(setup: Scripted) -> Ran {
        let signals = setup.signals;
        let seen = setup.seen;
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
                // The settings below keep the hold off: the landmarker is
                // never asked for.
                landmarker: move || Err::<garim_vision::Landmarker, _>(never),
                // The effect is off in these settings: never built.
                segmenter: segmenter_factory_or_none(None),
                cover: move |_| {
                    Ok(CopyingCover {
                        panic_at: cover_panic_at,
                    })
                },
            },
            settings: hold_off(UserSettings::default().pipeline(false)),
            signals,
            guard: setup.guard,
            matte: None,
            choice: Arc::new(garim_app::pipeline::SegmenterChoice::new(
                garim_vision::SegmenterKind::Landscape,
            )),
            preparing: Arc::default(),
            preparation: None::<fn() -> Result<garim_vision::Segmenter, StageError>>,
        };
        let options = lockstep_options(setup.words);
        let Ok(measured) = replay_with(&options, replay, None) else {
            panic!("the replay did not run");
        };
        Ran {
            measured,
            seen: crate::locked(&seen).clone(),
            detectors_alive: alive.load(Ordering::SeqCst),
            options,
        }
    }

    fn report_of(ran: &Ran) -> String {
        crate::report(&ran.options, ran.measured.delivered.len(), &ran.measured)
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
        let text = report_of(ran);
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
            ..Scripted::every(0, Step::Nothing)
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
            ..Scripted::every(0, Step::Nothing)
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
        let text = report_of(&ran);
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
            assert!(
                read.unmasked.is_some(),
                "row {send} had no exact status copy for its unmasked flag"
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

    /// While the reader is held after reading a row and before reporting
    /// it, the next frame is not delivered: completion is the reader's
    /// report, not the camera's send. Row 3 is clip frame 2's (row 0 is
    /// the start-up frame).
    #[test]
    fn completion_is_keyed_to_the_reader() {
        let setup = Scripted::every(6, Step::Face);
        setup.signals.hold_reader_at(3);
        let (signals, seen) = (Arc::clone(&setup.signals), Arc::clone(&setup.seen));
        // Held at row 3, the reader has read it, and its status copy has
        // counted that send. Then wait until the feeder is blocked on an
        // unfinished frame: keyed to the reader it is frame 2, whose row
        // is held; keyed to the camera's send, frame 2 would be finished
        // and the feeder blocked on frame 3. No real time is waited.
        let watcher = std::thread::spawn(move || {
            signals.wait_reader_held();
            let parked = signals.wait_parked();
            let seen_while_held = crate::locked(&seen).clone();
            signals.release_reader();
            (parked, seen_while_held)
        });
        let ran = run(setup);
        let (parked, seen_while_held) = watcher.join().unwrap();
        assert_eq!(parked, 2);
        assert!(!seen_while_held.contains(&3), "{seen_while_held:?}");
        assert_eq!(ran.seen, (0..6).collect::<Vec<u16>>());
    }

    /// The lockstep report's frame lines, feed line and frame columns, from
    /// a real run: what the paced formats and the lockstep choices print
    /// together.
    #[test]
    fn lockstep_report_of_a_real_run_with_frames() {
        let ran = run(Scripted {
            words: "--frames",
            ..Scripted::every(5, Step::Face)
        });
        let text = report_of(&ran);
        let lines: Vec<&str> = text.lines().collect();
        let frame_lines: Vec<&&str> = lines.iter().filter(|l| l.starts_with("f\t")).collect();
        assert_eq!(frame_lines.len(), 5);
        for (i, line) in frame_lines.iter().enumerate() {
            let fields: Vec<&str> = line.split('\t').collect();
            let offset = crate::rows::ms(Duration::from_millis(i as u64 * 33));
            assert_eq!(fields[..4], ["f", &i.to_string(), &offset, "-"], "{line}");
        }
        let columns = lines.iter().find(|l| l.starts_with("# frame columns:"));
        assert_eq!(
            columns.map(|line| line.split(' ').nth(6)),
            Some(Some("late_ms"))
        );
        let feed: Vec<&&str> = lines.iter().filter(|l| l.starts_with("# feed:")).collect();
        assert_eq!(
            feed,
            [&"# feed: delivered 5, skipped 0, unreadable 0, late -"]
        );
        let at = lines.iter().position(|l| *l == "# replay_measure").unwrap();
        assert_eq!(lines[at + 1], "# mode lockstep");
        assert!(lines.contains(&"# end wait: none in lockstep"));
        assert!(lines.contains(&"# load check: not applicable in lockstep"));
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("# ring:") && l.ends_with("sum - ms, max - ms"))
        );
        assert!(
            lines
                .iter()
                .any(|l| l.starts_with("# neutral causes:") && l.contains("cause waits -;"))
        );
        let cause_column = lines.iter().find(|l| l.starts_with("# cause column:"));
        assert!(
            cause_column.is_some_and(|line| line.contains(
                "means the copy, repeated until it had counted the row (at most 60 s), did not hold, \
                 that row's cause"
            ) && !line.contains("copies more")),
            "{cause_column:?}"
        );
        for paced_only in crate::rows::PACED_ONLY_CAVEATS {
            assert!(
                !lines.iter().any(|l| l.starts_with(paced_only)),
                "{paced_only}"
            );
        }
    }

    #[test]
    fn lockstep_counts_frames_that_never_reached_the_detector() {
        let ran = run(Scripted::every(4, Step::Face));
        assert!(
            report_of(&ran)
                .contains("\n# lockstep: delivered frames that never reached the detector: 0\n")
        );
        let feed = crate::rows::Feed {
            lockstep: true,
            delivered: 2,
            ..crate::rows::Feed::default()
        };
        let frames = crate::frames::FrameCounts {
            delivered: 2,
            not_detected: 1,
            composed: 1,
            ..crate::frames::FrameCounts::default()
        };
        let verdict = |feed: &crate::rows::Feed, frames: &crate::frames::FrameCounts| {
            crate::rows::verdict(
                &[],
                0,
                &crate::rows::Counts::default(),
                feed,
                &crate::plan::Calls::default(),
                frames,
            )
        };
        assert_eq!(
            verdict(&feed, &frames),
            "# NOT VALID: lockstep: 1 delivered frames never reached the detector"
        );
        // After a detect error the frames in its back-off are expected.
        let after_error = crate::frames::FrameCounts {
            detect_errors: 1,
            ..frames
        };
        assert!(!verdict(&feed, &after_error).contains("never reached the detector"));
        // A detect panic excuses nothing: its rebuild comes before the
        // next frame, so it skips no frame.
        let after_panic = crate::frames::FrameCounts {
            detect_panics: 1,
            ..frames
        };
        assert_eq!(
            verdict(&feed, &after_panic),
            "# NOT VALID: lockstep: 1 delivered frames never reached the detector"
        );
        // A paced run reads such frames on its load check line instead.
        let paced = crate::rows::Feed {
            lockstep: false,
            ..feed
        };
        assert!(!verdict(&paced, &frames).contains("never reached the detector"));
    }

    /// A `Restart` error on clip frame 3: the detector is rebuilt one
    /// capture timeout (167 ms) of capture time later, so the frames
    /// stamped inside that time are planned without a detection.
    #[test]
    fn lockstep_detect_restart_backs_off_in_clip_time() {
        let script: Script = Arc::new(|index| match index {
            3 => Step::Fail(Recovery::Restart),
            _ => Step::Face,
        });
        let ran = run(Scripted {
            script,
            ..Scripted::every(14, Step::Face)
        });
        assert_eq!(ran.measured.feed.lockstep_end, None);
        // Frame 3 errs at 99 ms; frames 4 to 8 (132 to 264 ms) lie within
        // 167 ms of it and are not given to a detector; frame 9 (297 ms)
        // is, to the rebuilt one.
        let detected: Vec<u16> = [0, 1, 2, 3].into_iter().chain(9..14).collect();
        assert_eq!(ran.seen, detected);
        // Rows: the start-up frame, then frames 0 to 13. The erring frame
        // and those in the back-off are neutral, none stalls the run.
        let (neutral, covered) = (Some(PolicyOutput::Neutral), Some(PolicyOutput::Covered));
        let mut expected = vec![neutral];
        expected.extend([covered; 3]);
        expected.extend([neutral; 1 + 5]);
        expected.extend([covered; 5]);
        assert_eq!(policies(&ran), expected);
    }

    #[test]
    fn lockstep_detect_fatal_reports_stopped_not_stalled() {
        let script: Script = Arc::new(|index| match index {
            2 => Step::Fail(Recovery::Fatal),
            _ => Step::Face,
        });
        let ran = run(Scripted {
            script,
            guard: Duration::from_secs(5),
            ..Scripted::every(6, Step::Face)
        });
        assert_eq!(ran.measured.feed.lockstep_end, None);
        assert_eq!(
            ran.measured.readings.stopped_by.map(|error| error.recovery),
            Some(Recovery::Fatal)
        );
        let text = report_of(&ran);
        assert!(!text.contains("stalled"), "{text}");
    }
}
