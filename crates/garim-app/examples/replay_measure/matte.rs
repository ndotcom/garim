// SPDX-License-Identifier: GPL-3.0-or-later
//! The person matte measured inside the real pipeline (`--matte`,
//! `--matte-every`, `--matte-thread`, `--composite blur`): what a
//! segmentation model costs the face cover, and what a background composite
//! costs the output thread. A measurement, not the feature: the model runs
//! through `garim_vision::hooks::MatteRunner`, a test hook, and nothing of
//! the matte reaches the product's own cover or policy.
//!
//! The detector wrapper segments on detect calls 0, n, 2n, ... (the count
//! survives a rebuild of the detector): inline on the inference thread, or
//! by downscaling there and posting the input into a one-slot, newest-wins
//! mailbox (`rust.md`'s bounded hand-off; the shape of
//! `pipeline/handoff.rs`: a mutex and a condition variable over buffers
//! swapped, never allocated per frame) that the tool's `replay-matte`
//! thread runs. Each matte is put into a table of [`TABLE_SLOTS`] made
//! before the run. The cover wrapper reads, after the product's cover drew,
//! which frame the output carries (its corner tags), and for a frame drawn
//! live looks up the newest matte captured at or before it, in one locked
//! call; with `--composite blur` it blends a whole-frame strong blur of the
//! camera frame, drawn by a second `FrameCover` of the product's, under the
//! drawn frame by the matte, and writes the corner tags back.
//!
//! Nothing here is the feature's cover policy: a failure is counted, never
//! sent to `Neutral`, because the composite is laid over a frame the
//! product's own policy already decided. The matte lives in buffers made
//! before the run; no weight is printed, logged or written, and the only
//! file read is the model.

use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use garim_app::platform::{LoopThread, raise_loop_thread};
use garim_core::test_support::{fake_plan, fixed_generation, run_cover};
use garim_core::{
    CaptureGeneration, CaptureTime, Cover, CoverInput, CoverPlan, FaceLostSetting, Frame,
    FrameBuffer, FrameMut, FrameSize, FrameStamp, PixelFormat, PolicyOutput, Recovery, Stage,
    StageError,
};
use garim_render::{CoverArtwork, FrameCover, RenderSettings};
use garim_vision::{SegmenterKind, segmenter_input_for};

use crate::delay::{Slept, SleptTotals};
use crate::locked;
use crate::tag::{self, Corners, PATTERN};

/// Mattes the table keeps: a late send may be up to one second old by its
/// capture, about 30 frames at 30 fps; 32 slots of 36,864 weights are about
/// 4.7 MB, made once.
pub(crate) const TABLE_SLOTS: usize = 32;

/// One model run over the prepared input into the matte's weights.
pub(crate) type Segmenter = Box<dyn FnMut(&[f32], &mut [f32]) -> Result<(), StageError> + Send>;

/// Builds a segmenter: with each detector build (inline), or once on the
/// matte thread.
pub(crate) type SegmenterFactory =
    Arc<dyn Fn() -> Result<Segmenter, StageError> + Send + Sync + 'static>;

/// A matte put into the table: the frame it was made from, its run's time,
/// and the hand-over's time when it was made on the own thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Made {
    pub(crate) stamp: FrameStamp,
    pub(crate) segment: Duration,
    pub(crate) handover: Option<Duration>,
}

/// What [`MatteTable::newest_for`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Lookup {
    Found(Made),
    /// No matte at or before the frame in its generation was ever put.
    None,
    /// One was, and had left the table.
    Evicted,
}

struct Slot {
    made: Option<Made>,
    weights: Box<[f32]>,
}

struct Slots {
    slots: Vec<Slot>,
    /// The generation of the newest put and the earliest capture time put
    /// in it, so a lookup can tell a matte pushed out from none at all.
    /// Limit: one generation only; a lookup in an older one reads `None`
    /// where it could read `Evicted` (the tool's runs restart the capture
    /// rarely).
    first: Option<(CaptureGeneration, CaptureTime)>,
}

/// The mattes made so far, [`TABLE_SLOTS`] of them, written by the thread
/// that runs the model and read by the cover wrapper; every buffer is made
/// in [`MatteTable::new`]. Its `Debug` prints no weight.
pub(crate) struct MatteTable {
    slots: Mutex<Slots>,
    /// The kind of every matte kept, and so their length.
    kind: SegmenterKind,
}

impl fmt::Debug for MatteTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MatteTable").finish_non_exhaustive()
    }
}

/// A matte's order: capture time, ties broken by the capture sequence.
fn order(stamp: FrameStamp) -> (CaptureTime, u64) {
    (stamp.time(), stamp.sequence())
}

impl MatteTable {
    /// A table of `kind`'s mattes.
    pub(crate) fn new(kind: SegmenterKind) -> MatteTable {
        let slots = (0..TABLE_SLOTS)
            .map(|_| Slot {
                made: None,
                weights: vec![0.0; kind.len()].into_boxed_slice(),
            })
            .collect();
        MatteTable {
            slots: Mutex::new(Slots { slots, first: None }),
            kind,
        }
    }

    /// The kind of the mattes kept.
    pub(crate) fn kind(&self) -> SegmenterKind {
        self.kind
    }

    /// Copies `weights` into an empty slot, or over the oldest matte by
    /// [`order`]. Weights of another length than the kind's are not put.
    pub(crate) fn put(&self, made: Made, weights: &[f32]) {
        if weights.len() != self.kind.len() {
            return;
        }
        let (generation, time) = (made.stamp.generation(), made.stamp.time());
        let mut table = locked(&self.slots);
        table.first = match table.first {
            Some((seen, first)) if seen == generation => Some((seen, first.min(time))),
            _ => Some((generation, time)),
        };
        let free = table.slots.iter().position(|slot| slot.made.is_none());
        let oldest = || {
            let ordered = table.slots.iter().enumerate();
            ordered
                .min_by_key(|(_, slot)| slot.made.map(|made| order(made.stamp)))
                .map(|(at, _)| at)
        };
        let Some(at) = free.or_else(oldest) else {
            return;
        };
        let slot = &mut table.slots[at];
        slot.made = Some(made);
        slot.weights.copy_from_slice(weights);
    }

    /// The newest matte of `stamp`'s generation captured at or before it
    /// (time, then sequence), in one locked call; its weights are copied
    /// into `out` when given (and of the matte's length), so an age is
    /// never paired with another matte's weights.
    pub(crate) fn newest_for(&self, stamp: FrameStamp, out: Option<&mut [f32]>) -> Lookup {
        let table = locked(&self.slots);
        let best = table
            .slots
            .iter()
            .filter_map(|slot| slot.made.map(|made| (made, slot)))
            .filter(|(made, _)| {
                made.stamp.generation() == stamp.generation() && order(made.stamp) <= order(stamp)
            })
            .max_by_key(|(made, _)| order(made.stamp));
        if let Some((made, slot)) = best {
            if let Some(out) = out.filter(|out| out.len() == slot.weights.len()) {
                out.copy_from_slice(&slot.weights);
            }
            return Lookup::Found(made);
        }
        match table.first {
            Some((generation, first))
                if generation == stamp.generation() && first <= stamp.time() =>
            {
                Lookup::Evicted
            }
            _ => Lookup::None,
        }
    }
}

/// The run counts shared by the segmenting wrappers and the matte thread:
/// fixed atomics, nothing recorded per frame.
#[derive(Default)]
pub(crate) struct MatteTotals {
    /// Model runs begun (a failed downscale counts as a run that failed).
    runs: AtomicU64,
    errors: AtomicU64,
    /// Detect calls the schedule passed over.
    skipped: AtomicU64,
    /// Inline segmenters that could not be built with a detector.
    rebuild_failed: AtomicU64,
    /// Inline segmenter runs that panicked (the panic itself unwinds out of
    /// `detect`, as the product's detect panic would).
    segmenter_panicked: AtomicU64,
    /// Compositors that could not be built with a cover.
    compositor_build_failed: AtomicU64,
    thread_panicked: AtomicBool,
    segment: Slept,
    handover: Slept,
}

/// What the report prints of the matte's runs, copied once after the stop.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MatteReport {
    pub(crate) runs: u64,
    pub(crate) errors: u64,
    pub(crate) skipped: u64,
    pub(crate) replaced: u64,
    pub(crate) rebuild_failed: u64,
    pub(crate) segmenter_panicked: u64,
    pub(crate) compositor_build_failed: u64,
    pub(crate) thread_panicked: bool,
    /// The matte thread did not stop within [`MATTE_STOP_BOUND`] and was
    /// left running.
    pub(crate) thread_left: bool,
    pub(crate) segment: SleptTotals,
    pub(crate) handover: SleptTotals,
}

impl MatteTotals {
    /// The counts as they stand, with the mailbox's replacements.
    pub(crate) fn report(&self, replaced: u64) -> MatteReport {
        let load = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
        MatteReport {
            runs: load(&self.runs),
            errors: load(&self.errors),
            skipped: load(&self.skipped),
            replaced,
            rebuild_failed: load(&self.rebuild_failed),
            segmenter_panicked: load(&self.segmenter_panicked),
            compositor_build_failed: load(&self.compositor_build_failed),
            thread_panicked: self.thread_panicked.load(Ordering::Relaxed),
            thread_left: false,
            segment: self.segment.snapshot(),
            handover: self.handover.snapshot(),
        }
    }

    fn bump(counter: &AtomicU64) {
        counter.fetch_add(1, Ordering::Relaxed);
    }
}

struct Mail {
    input: Box<[f32]>,
    stamp: Option<FrameStamp>,
    /// The downscale and the post of the waiting input, on the detector
    /// thread.
    handover: Duration,
    stop: bool,
    replaced: u64,
    /// The matte thread has ended, however it ended.
    done: bool,
}

/// The one-slot, newest-wins hand-off of a prepared input from the
/// detector thread to the matte thread. The poster never waits: it swaps
/// its buffer with the slot's under the lock (no allocation) and replaces
/// a waiting input, counting it.
pub(crate) struct Mailbox {
    mail: Mutex<Mail>,
    wake: Condvar,
}

impl Mailbox {
    /// A mailbox for inputs of `kind`.
    pub(crate) fn new(kind: SegmenterKind) -> Mailbox {
        let mailbox = Mailbox {
            mail: Mutex::new(Mail {
                input: vec![0.0; kind.input_len()].into_boxed_slice(),
                stamp: None,
                handover: Duration::ZERO,
                stop: false,
                replaced: 0,
                done: false,
            }),
            wake: Condvar::new(),
        };
        // Boxes the pthread primitives on Apple systems now, not per
        // frame, as `pipeline/handoff.rs` does.
        drop(locked(&mailbox.mail));
        mailbox.wake.notify_all();
        mailbox
    }

    /// Hands `input` over for the frame `stamp`, taking the slot's buffer
    /// back in its place; returns the hand-over's time since `began`.
    pub(crate) fn post(
        &self,
        stamp: FrameStamp,
        input: &mut Box<[f32]>,
        began: Instant,
    ) -> Duration {
        let mut mail = locked(&self.mail);
        std::mem::swap(&mut mail.input, input);
        if mail.stamp.replace(stamp).is_some() {
            mail.replaced += 1;
        }
        mail.handover = began.elapsed();
        let handover = mail.handover;
        drop(mail);
        // All: a stop may wait on the same condition variable.
        self.wake.notify_all();
        handover
    }

    /// The waiting input, swapped into `input`, with its stamp and
    /// hand-over; waits for one. `None` once stopped with none waiting: an
    /// input posted before the stop is always taken first.
    fn take(&self, input: &mut Box<[f32]>) -> Option<(FrameStamp, Duration)> {
        let mut mail = locked(&self.mail);
        loop {
            if let Some(stamp) = mail.stamp.take() {
                std::mem::swap(&mut mail.input, input);
                return Some((stamp, mail.handover));
            }
            if mail.stop {
                return None;
            }
            mail = self.wake.wait(mail).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn stop(&self) {
        locked(&self.mail).stop = true;
        self.wake.notify_all();
    }

    pub(crate) fn replaced(&self) -> u64 {
        locked(&self.mail).replaced
    }

    /// Marks the matte thread ended and wakes a stop waiting for it.
    fn finished(&self) {
        locked(&self.mail).done = true;
        self.wake.notify_all();
    }

    /// Whether the matte thread ended within `bound`.
    fn ended_within(&self, bound: Duration) -> bool {
        let mail = locked(&self.mail);
        let (mail, _) = self
            .wake
            .wait_timeout_while(mail, bound, |mail| !mail.done)
            .unwrap_or_else(PoisonError::into_inner);
        mail.done
    }
}

/// How long a stop waits for the matte thread before leaving it running:
/// a run of the matte model takes milliseconds, so a thread still busy
/// after two seconds is stuck in a run that a stop cannot end (ONNX
/// Runtime's terminate needs the run options, which only that thread may
/// touch). The pipeline bounds its own wait for a hung detection the same
/// way, with twice its frame wait, a value of the run rather than a named
/// constant (`Pipeline::shut_down`).
pub(crate) const MATTE_STOP_BOUND: Duration = Duration::from_secs(2);

/// How a stop of the matte thread ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stopped {
    /// The thread ended within the bound and was joined.
    Joined,
    /// It did not; it was left running, detached.
    Left,
}

/// Marks the matte thread ended when its body returns or unwinds.
struct Finished<'a>(&'a Mailbox);

impl Drop for Finished<'_> {
    fn drop(&mut self) {
        self.0.finished();
    }
}

/// The `replay-matte` thread: it builds its own segmenter, raised as the
/// inference thread, and runs each input it takes from the mailbox.
/// Stopped by [`MatteWorker::stop_within`] or on drop, after the
/// pipeline: unless it is stuck in a run, it runs the input waiting at that
/// moment, if any, and exits; a thread still running after the bound is
/// left, never waited for.
pub(crate) struct MatteWorker {
    mailbox: Arc<Mailbox>,
    handle: Option<JoinHandle<()>>,
}

/// What the matte thread writes to.
#[derive(Clone)]
pub(crate) struct MatteSink {
    pub(crate) table: Arc<MatteTable>,
    pub(crate) totals: Arc<MatteTotals>,
}

impl MatteWorker {
    /// Starts the thread and waits until its segmenter is built, so a model
    /// that does not build stops the tool before the pipeline starts.
    pub(crate) fn start(
        make: SegmenterFactory,
        mailbox: Arc<Mailbox>,
        sink: MatteSink,
    ) -> Result<MatteWorker, String> {
        let (ready, built) = mpsc::channel();
        let posted = Arc::clone(&mailbox);
        let handle = thread::Builder::new()
            .name("replay-matte".to_owned())
            .spawn(move || {
                let _finished = Finished(&posted);
                // What macOS grants is not printed; Windows and Linux are
                // not asked (`platform::raise_loop_thread`).
                let _ = raise_loop_thread(LoopThread::Inference);
                let segment = match make() {
                    Ok(segment) => segment,
                    Err(error) => {
                        let _ = ready.send(Err(error));
                        return;
                    }
                };
                let _ = ready.send(Ok(()));
                let work = AssertUnwindSafe(|| run_mail(segment, &posted, &sink));
                if catch_unwind(work).is_err() {
                    sink.totals.thread_panicked.store(true, Ordering::Relaxed);
                }
            })
            .map_err(|error| format!("cannot start the replay-matte thread: {error}"))?;
        let worker = MatteWorker {
            mailbox,
            handle: Some(handle),
        };
        match built.recv() {
            Ok(Ok(())) => Ok(worker),
            Ok(Err(error)) => Err(format!(
                "the --matte model could not be built ({})",
                crate::error_words(error)
            )),
            Err(_) => Err("the replay-matte thread ended before its model was built".to_owned()),
        }
    }

    /// Tells the thread to stop and waits at most `bound` for it to end:
    /// then it is joined, or else left running (its handle dropped, which
    /// detaches it). A panic of its work was caught and counted; one
    /// outside it is a set-up failure.
    pub(crate) fn stop_within(mut self, bound: Duration) -> Result<Stopped, String> {
        self.stop_and_join(bound)
    }

    fn stop_and_join(&mut self, bound: Duration) -> Result<Stopped, String> {
        let Some(handle) = self.handle.take() else {
            return Ok(Stopped::Joined);
        };
        self.mailbox.stop();
        if !self.mailbox.ended_within(bound) {
            return Ok(Stopped::Left);
        }
        handle
            .join()
            .map(|()| Stopped::Joined)
            .map_err(|_| "the replay-matte thread panicked".to_owned())
    }
}

impl Drop for MatteWorker {
    /// As [`MatteWorker::stop_within`] with [`MATTE_STOP_BOUND`]: never
    /// blocks beyond the bound.
    fn drop(&mut self) {
        let _ = self.stop_and_join(MATTE_STOP_BOUND);
    }
}

/// The matte thread's loop: take, run, put, until stopped with nothing
/// waiting. Its buffers are made once, here, of the table's kind.
fn run_mail(mut segment: Segmenter, mailbox: &Mailbox, sink: &MatteSink) {
    let kind = sink.table.kind();
    let mut input = vec![0.0; kind.input_len()].into_boxed_slice();
    let mut weights = vec![0.0; kind.len()].into_boxed_slice();
    while let Some((stamp, handover)) = mailbox.take(&mut input) {
        MatteTotals::bump(&sink.totals.runs);
        let began = Instant::now();
        if segment(&input, &mut weights).is_err() {
            MatteTotals::bump(&sink.totals.errors);
            continue;
        }
        let segment = began.elapsed();
        sink.totals.segment.record(segment);
        let made = Made {
            stamp,
            segment,
            handover: Some(handover),
        };
        sink.table.put(made, &weights);
    }
}

/// What a segmenting detector wrapper is built from, kept across rebuilds.
#[derive(Clone)]
pub(crate) struct SegmentingParts {
    pub(crate) every: std::num::NonZeroU32,
    /// Detect calls so far, across rebuilds: the schedule's count.
    pub(crate) calls: Arc<AtomicU64>,
    pub(crate) sink: MatteSink,
    pub(crate) route: RouteParts,
}

/// Where a segmenting wrapper sends its input.
#[derive(Clone)]
pub(crate) enum RouteParts {
    /// A segmenter built with each detector, run in `detect`.
    Inline(SegmenterFactory),
    /// The matte thread's mailbox.
    Mailbox(Arc<Mailbox>),
}

enum Route {
    Inline {
        segment: Segmenter,
        weights: Box<[f32]>,
    },
    Mailbox(Arc<Mailbox>),
}

/// The detector wrapper's matte side: its buffers are made with the
/// wrapper, never per frame.
pub(crate) struct Segmenting {
    /// The table's kind: what the input is filled for.
    kind: SegmenterKind,
    every: u64,
    calls: Arc<AtomicU64>,
    input: Box<[f32]>,
    route: Route,
    sink: MatteSink,
}

impl SegmentingParts {
    /// A wrapper's matte side. An inline segmenter that cannot be built
    /// turns segmenting off for this detector and is counted (the detector
    /// itself is still built, as the product's would be).
    pub(crate) fn build(&self) -> Option<Segmenting> {
        let kind = self.sink.table.kind();
        let route = match &self.route {
            RouteParts::Mailbox(mailbox) => Route::Mailbox(Arc::clone(mailbox)),
            RouteParts::Inline(make) => match make() {
                Ok(segment) => Route::Inline {
                    segment,
                    weights: vec![0.0; kind.len()].into_boxed_slice(),
                },
                Err(_) => {
                    MatteTotals::bump(&self.sink.totals.rebuild_failed);
                    return None;
                }
            },
        };
        Some(Segmenting {
            kind,
            every: u64::from(self.every.get()),
            calls: Arc::clone(&self.calls),
            input: vec![0.0; kind.input_len()].into_boxed_slice(),
            route,
            sink: self.sink.clone(),
        })
    }
}

impl Segmenting {
    /// Counts a detect call on the schedule without segmenting: the detect
    /// failed, so the product sends that frame neutral.
    pub(crate) fn pass(&mut self) {
        self.calls.fetch_add(1, Ordering::Relaxed);
    }

    /// Segments `frame` when this detect call is on the schedule: inline,
    /// the run and the table's put; own thread, the downscale and the post.
    /// Never fails: an error is counted and stores no matte.
    pub(crate) fn segment(&mut self, frame: &Frame<'_>) {
        let totals = &self.sink.totals;
        if !self
            .calls
            .fetch_add(1, Ordering::Relaxed)
            .is_multiple_of(self.every)
        {
            MatteTotals::bump(&totals.skipped);
            return;
        }
        let began = Instant::now();
        let prepared = segmenter_input_for(self.kind, frame, &mut self.input);
        match &mut self.route {
            Route::Mailbox(mailbox) if prepared => {
                totals
                    .handover
                    .record(mailbox.post(frame.stamp(), &mut self.input, began));
            }
            Route::Inline { segment, weights } if prepared => {
                MatteTotals::bump(&totals.runs);
                // Counts a panic of the run without catching it: it unwinds
                // out of `detect`, where the pipeline catches it.
                let mut unwinding = OnUnwind {
                    counter: &totals.segmenter_panicked,
                    armed: true,
                };
                let result = segment(&self.input, weights);
                unwinding.armed = false;
                if result.is_err() {
                    MatteTotals::bump(&totals.errors);
                    return;
                }
                let segment = began.elapsed();
                totals.segment.record(segment);
                let made = Made {
                    stamp: frame.stamp(),
                    segment,
                    handover: None,
                };
                self.sink.table.put(made, weights);
            }
            Route::Mailbox(_) | Route::Inline { .. } => {
                MatteTotals::bump(&totals.runs);
                MatteTotals::bump(&totals.errors);
            }
        }
    }
}

/// Bumps `counter` when dropped while still armed: only by an unwind out of
/// the call it was armed around.
struct OnUnwind<'a> {
    counter: &'a AtomicU64,
    armed: bool,
}

impl Drop for OnUnwind<'_> {
    fn drop(&mut self) {
        if self.armed {
            MatteTotals::bump(self.counter);
        }
    }
}

/// A matte's age at a frame: by capture sequence and by capture time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Aged {
    pub(crate) frames: u64,
    pub(crate) age: Duration,
    pub(crate) segment: Duration,
    pub(crate) handover: Option<Duration>,
}

/// What a cover call's output said of the matte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MatteRead {
    /// Drawn live, and a matte was found.
    Used(Aged),
    /// Drawn live; no matte at or before it in its generation.
    None,
    /// Drawn live; one existed and had left the table.
    Evicted,
    /// The output carries another frame than the plan's (a stand or a
    /// freeze).
    Stood,
    /// Its corners do not read, or the plan's frame is unknown.
    Unknown,
    /// A whole-frame policy keeps no camera picture.
    Whole,
}

/// What the composite did on a frame that used a matte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Composited {
    /// From before the matte's lookup to after the corners were written
    /// back.
    Drawn(Duration),
    /// The blur or the blend could not be drawn: a blur that failed left
    /// the frame as the product drew it; a blend that stopped at a row it
    /// could not read left it as far as it got. Its corners are written
    /// back.
    BlurError,
    /// Caught; the frame may be partly composited, its corners written
    /// back.
    Panicked,
}

/// The cover call's matte record: the matte part with `--matte`, and the
/// composite part with `--composite` on a frame that used a matte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MatteUse {
    pub(crate) matte: MatteRead,
    pub(crate) composite: Option<Composited>,
}

impl MatteUse {
    fn only(matte: MatteRead) -> MatteUse {
        MatteUse {
            matte,
            composite: None,
        }
    }
}

/// What the cover wrapper's matte side is built from with each cover.
#[derive(Clone)]
pub(crate) struct CoverMatteParts {
    pub(crate) table: Arc<MatteTable>,
    /// `Some` with `--composite blur`.
    pub(crate) composite: Option<CompositeParts>,
    /// Where a compositor that cannot be built is counted.
    pub(crate) totals: Arc<MatteTotals>,
}

/// The second cover's size, settings and artwork.
#[derive(Clone)]
pub(crate) struct CompositeParts {
    pub(crate) size: FrameSize,
    /// The run's own render settings; only its strong blur is drawn.
    pub(crate) render: RenderSettings,
    pub(crate) covers: CoverArtwork,
}

/// The cover wrapper's matte side.
pub(crate) struct CoverMatte {
    pub(crate) table: Arc<MatteTable>,
    /// `Some` with `--composite blur`.
    pub(crate) compositor: Option<Compositor>,
}

impl CoverMatteParts {
    /// The matte side of one cover, with its compositor's buffers. A
    /// compositor that cannot be built (a size that overflows) turns
    /// compositing off for this cover and is counted: the product's cover
    /// is still built, as it would be without `--composite`.
    pub(crate) fn build(&self) -> CoverMatte {
        let compositor = self.composite.as_ref().and_then(|parts| {
            let built = Compositor::new(parts, self.table.kind());
            if built.is_err() {
                MatteTotals::bump(&self.totals.compositor_build_failed);
            }
            built.ok()
        });
        CoverMatte {
            table: Arc::clone(&self.table),
            compositor,
        }
    }
}

/// The corner patterns of `out`, from its first and last rows.
fn save_corners(out: &mut FrameMut<'_>) -> Option<[[u8; PATTERN]; 4]> {
    let size = out.size();
    let row = usize::try_from(size.width()).ok()?.checked_mul(4)?;
    let last = usize::try_from(size.height()).ok()?.checked_sub(1)?;
    let (bytes, stride) = out.plane_mut();
    let first = bytes.get(..row)?;
    let start = last.checked_mul(stride)?;
    let last = bytes.get(start..start.checked_add(row)?)?;
    tag::row_patterns(first, last)
}

/// Writes `corners` back where [`save_corners`] read them.
fn restore_corners(out: &mut FrameMut<'_>, corners: &[[u8; PATTERN]; 4]) {
    let last = out.size().height().saturating_sub(1);
    for (y, [left, right]) in [(0, [0, 1]), (last, [2, 3])] {
        if let Some(row) = out.row_mut(y) {
            if let Some(start) = row.first_chunk_mut::<PATTERN>() {
                *start = corners[left];
            }
            if let Some(end) = row.last_chunk_mut::<PATTERN>() {
                *end = corners[right];
            }
        }
    }
}

impl CoverMatte {
    /// After the product's cover drew `out` for `input` (plan for clip
    /// frame `planned`): what the output carries, the matte for a frame
    /// drawn live, and the composite.
    pub(crate) fn after_cover(
        &mut self,
        input: &CoverInput<'_>,
        out: &mut FrameMut<'_>,
        planned: Option<u16>,
    ) -> MatteUse {
        if !tag::keeps_tag(input.policy()) {
            return MatteUse::only(MatteRead::Whole);
        }
        let Some(corners) = save_corners(out) else {
            return MatteUse::only(MatteRead::Unknown);
        };
        match (tag::read_corners(&corners), planned) {
            (Corners::Index { index, .. }, Some(planned)) if index == planned => {}
            (Corners::Index { .. }, Some(_)) => return MatteUse::only(MatteRead::Stood),
            _ => return MatteUse::only(MatteRead::Unknown),
        }
        let began = Instant::now();
        let stamp = input.frame().stamp();
        let out_weights = self.compositor.as_mut().map(|c| &mut c.matte[..]);
        let made = match self.table.newest_for(stamp, out_weights) {
            Lookup::Found(made) => made,
            Lookup::None => return MatteUse::only(MatteRead::None),
            Lookup::Evicted => return MatteUse::only(MatteRead::Evicted),
        };
        let composite = self.compositor.as_mut().map(|compositor| {
            let drawn = compositor.draw(input.frame(), out);
            restore_corners(out, &corners);
            drawn.map_or_else(|failed| failed, |()| Composited::Drawn(began.elapsed()))
        });
        MatteUse {
            matte: MatteRead::Used(aged(made, stamp)),
            composite,
        }
    }
}

fn aged(made: Made, stamp: FrameStamp) -> Aged {
    Aged {
        frames: stamp.sequence().saturating_sub(made.stamp.sequence()),
        age: stamp
            .time()
            .checked_duration_since(made.stamp.time())
            .unwrap_or_default(),
        segment: made.segment,
        handover: made.handover,
    }
}

/// The background composite: a second cover drawing the whole-frame
/// strong blur of the camera frame into its own buffer, and the blend.
/// Every buffer and the plan are made in [`Compositor::new`].
pub(crate) struct Compositor {
    blur: Box<dyn Cover + Send>,
    plan: CoverPlan,
    blurred: FrameBuffer,
    /// The matte copied out of the table for this frame, of `kind`.
    matte: Box<[f32]>,
    kind: SegmenterKind,
}

const RENDER_FATAL: StageError = StageError {
    stage: Stage::Render,
    recovery: Recovery::Fatal,
};

impl Compositor {
    /// The product's `FrameCover` with the run's settings, keeping no frame
    /// (no freeze, no hold: it never stands), drawing a whole-frame blur.
    fn new(parts: &CompositeParts, kind: SegmenterKind) -> Result<Compositor, StageError> {
        let render = RenderSettings {
            keep_covered: false,
            mask_hold: false,
            ..parts.render
        };
        let blur = FrameCover::new(parts.size, render, parts.covers.clone())?;
        Compositor::with_blur(Box::new(blur), parts.size, kind)
    }

    /// With `blur` as the second cover, for frames of `size` and mattes of
    /// `kind`. The plan is built once: the cover reads no stamp of a plan
    /// without masks.
    pub(crate) fn with_blur(
        blur: Box<dyn Cover + Send>,
        size: FrameSize,
        kind: SegmenterKind,
    ) -> Result<Compositor, StageError> {
        let blurred = FrameBuffer::new(PixelFormat::Bgra8, size).map_err(|_| RENDER_FATAL)?;
        let own = blurred.frame(
            fixed_generation(0),
            0,
            CaptureTime::from_duration(Duration::ZERO),
        );
        let strong = PolicyOutput::FaceNotFound(FaceLostSetting::StrongBlur);
        Ok(Compositor {
            blur,
            plan: fake_plan(own.stamp(), strong, &[]),
            blurred,
            matte: vec![0.0; kind.len()].into_boxed_slice(),
            kind,
        })
    }

    /// Draws the blur of `frame` and blends it under `out` by the matte; a
    /// panic in either is caught here, so it is never the product's cover
    /// panic.
    fn draw(&mut self, frame: Frame<'_>, out: &mut FrameMut<'_>) -> Result<(), Composited> {
        let drawn = catch_unwind(AssertUnwindSafe(|| {
            run_cover(&mut *self.blur, frame, &self.plan, self.blurred.frame_mut()).ok()?;
            let view = self.blurred.frame(
                fixed_generation(0),
                0,
                CaptureTime::from_duration(Duration::ZERO),
            );
            blend(out, &view, &self.matte, self.kind).then_some(())
        }));
        match drawn {
            Ok(Some(())) => Ok(()),
            Ok(None) => Err(Composited::BlurError),
            Err(_) => Err(Composited::Panicked),
        }
    }
}

/// The two matte indices around `at` on an axis of `n` and the fraction
/// between them; the upper one is clamped to the last.
fn neighbours(at: f32, n: usize) -> (usize, usize, f32) {
    let low = (at.max(0.0) as usize).min(n - 1);
    (low, (low + 1).min(n - 1), at - low as f32)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Blends `blurred` under `out` by `matte` of `kind`, in place: output
/// pixel (x, y) reads the matte bilinearly at u = mw x / W, v = mh y / H,
/// the matte's own width and height (the inverse of the input's mapping
/// for that kind, so the matte lines up with what the model was fed), w in
/// [0, 1]; each of B, G, R becomes w out + (1 - w) blurred, rounded; alpha
/// is left. False, with `out` untouched, when the sizes or the matte's
/// length do not fit.
pub(crate) fn blend(
    out: &mut FrameMut<'_>,
    blurred: &Frame<'_>,
    matte: &[f32],
    kind: SegmenterKind,
) -> bool {
    let size = out.size();
    if blurred.size() != size || matte.len() != kind.len() {
        return false;
    }
    let (matte_width, matte_height) = (kind.width(), kind.height());
    let (width, height) = (size.width() as f32, size.height() as f32);
    let row_of = |index: usize| &matte[index * matte_width..(index + 1) * matte_width];
    for y in 0..size.height() {
        let (y0, y1, fy) = neighbours(y as f32 * matte_height as f32 / height, matte_height);
        let (Some(row), Some(under)) = (out.row_mut(y), blurred.row(y)) else {
            return false;
        };
        let (top, bottom) = (row_of(y0), row_of(y1));
        let pixels = row.as_chunks_mut::<4>().0.iter_mut();
        for (x, (pixel, below)) in pixels.zip(under.as_chunks::<4>().0).enumerate() {
            let (x0, x1, fx) = neighbours(x as f32 * matte_width as f32 / width, matte_width);
            let upper = lerp(top[x0], top[x1], fx);
            let lower = lerp(bottom[x0], bottom[x1], fx);
            let w = lerp(upper, lower, fy).clamp(0.0, 1.0);
            for (channel, under) in pixel.iter_mut().zip(below).take(3) {
                let mixed = w * f32::from(*channel) + (1.0 - w) * f32::from(*under);
                // In [0, 255]: the cast truncates a non-negative number.
                *channel = (mixed + 0.5) as u8;
            }
        }
    }
    true
}

/// What a run with `--matte` is set up from: the segmenter's factory, and
/// the second cover's parts with `--composite blur`.
pub(crate) struct MatteSetup {
    pub(crate) make: SegmenterFactory,
    pub(crate) composite: Option<CompositeParts>,
}

/// One run's matte: the parts the wrappers are built from, the shared
/// totals and, on the own thread, the mailbox and the worker.
pub(crate) struct MatteRun {
    pub(crate) segmenting: SegmentingParts,
    pub(crate) cover: CoverMatteParts,
    totals: Arc<MatteTotals>,
    mailbox: Option<Arc<Mailbox>>,
    worker: Option<MatteWorker>,
}

impl MatteRun {
    /// Makes the table and, for the own thread, starts the worker and waits
    /// until its segmenter is built: before the pipeline starts.
    pub(crate) fn start(
        setup: MatteSetup,
        ask: &crate::args::MatteAsk,
    ) -> Result<MatteRun, String> {
        let sink = MatteSink {
            table: Arc::new(MatteTable::new(ask.kind)),
            totals: Arc::new(MatteTotals::default()),
        };
        let (route, mailbox, worker) = match ask.thread {
            crate::args::MatteThread::Inference => (RouteParts::Inline(setup.make), None, None),
            crate::args::MatteThread::Own => {
                let mailbox = Arc::new(Mailbox::new(ask.kind));
                let worker = MatteWorker::start(setup.make, Arc::clone(&mailbox), sink.clone())?;
                (
                    RouteParts::Mailbox(Arc::clone(&mailbox)),
                    Some(mailbox),
                    Some(worker),
                )
            }
        };
        Ok(MatteRun {
            cover: CoverMatteParts {
                table: Arc::clone(&sink.table),
                composite: setup.composite,
                totals: Arc::clone(&sink.totals),
            },
            totals: Arc::clone(&sink.totals),
            segmenting: SegmentingParts {
                every: ask.every,
                calls: Arc::new(AtomicU64::new(0)),
                sink,
                route,
            },
            mailbox,
            worker,
        })
    }

    /// Stops the worker within `bound` (the run passes
    /// [`MATTE_STOP_BOUND`]; called after the pipeline has stopped), then
    /// copies the counts once; a worker left running is reported, and what
    /// it may still write is never read.
    pub(crate) fn finish(mut self, bound: Duration) -> Result<MatteReport, String> {
        let stopped = match self.worker.take() {
            Some(worker) => worker.stop_within(bound)?,
            None => Stopped::Joined,
        };
        let replaced = self
            .mailbox
            .as_ref()
            .map_or(0, |mailbox| mailbox.replaced());
        Ok(MatteReport {
            thread_left: stopped == Stopped::Left,
            ..self.totals.report(replaced)
        })
    }
}

pub(crate) mod text;

#[cfg(test)]
pub(crate) mod tests;
