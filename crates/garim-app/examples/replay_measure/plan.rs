// SPDX-License-Identifier: GPL-3.0-or-later
//! What the wrappers record on the pipeline's threads, and the join of
//! those records to the sent rows. Pure: the tables are made before the
//! run, written by fixed-size records, and read only once it is over. The
//! detector's table ([`DetectTable`]) is one atomic byte per clip frame.
//!
//! Each call of the cover is a [`Compose`], numbered in call order; the
//! number is the mark the cover wrapper writes into the frame it drew
//! (`tag.rs`), so a sent row names its compose by that mark, not by its
//! place in the send order. A row whose mark the output thread wiped (the
//! frame was refilled neutral after the cover drew: `CoverFailed`) is
//! joined by position, and only where the position is unambiguous: the
//! unmarked rows between two marked ones take the composes between those
//! marks in order when their numbers match, and are unknown otherwise.
//! WebRTC's frame analyzers infer from order the same way: the old
//! `rtc_tools/frame_analyzer/video_quality_analysis.cc` gives an
//! undecodable run a meaning only when it is unambiguous, and the current
//! `test/pc/e2e/analyzer/video/default_video_quality_analyzer.cc` marks
//! the ids queued between two rendered ids by order alone.

use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use garim_app::pipeline::Readiness;
use garim_core::{
    CoverInput, FaceTrack, Fallback, Frame, Observation, PolicyOutput, RegionDraw, Slot,
    StandRequest,
};
use garim_vision::{CropSource, MAX_FOLLOWED};

use crate::matte::MatteUse;
use crate::tag::{self, Corners};

/// Regions listed per compose; more are counted.
pub(crate) const MOST_REGIONS: usize = 4;

/// Tracks whose gate verdict is kept per capture frame: the pipeline
/// follows at most two faces' landmarks.
const MOST_VERDICTS: usize = 2;

/// How the plan asked a region to be drawn; a mask with the slot it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Draw {
    AsStyle,
    Mask(Slot),
    Blur,
}

/// One listed region of a plan: its track (a per-run counter, not an
/// identity) and its draw choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RegionPlan {
    pub(crate) track: Option<u32>,
    pub(crate) draw: Draw,
}

/// One call of the cover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Compose {
    /// The call's number, from 0: the mark it writes.
    pub(crate) sequence: u64,
    /// The input frame's clip index (its corner tags), `None` if they do
    /// not read.
    pub(crate) planned: Option<u16>,
    pub(crate) policy: PolicyOutput,
    /// The plan's stand request, if it carried one: `Copy`, kept in the
    /// record as the cover was handed it, on the capture clock.
    pub(crate) stand: Option<StandRequest>,
    /// Every region of the plan, saturating.
    pub(crate) regions: u8,
    pub(crate) listed: [Option<RegionPlan>; MOST_REGIONS],
    /// The inner cover returned `Err`; no mark was written.
    pub(crate) inner_error: bool,
    /// What the output said of the matte, with `--matte` and a cover call
    /// that drew (`matte.rs`); `None` otherwise.
    pub(crate) matte: Option<MatteUse>,
    /// The scene light's value the call drew masks with, as
    /// `CoverInput::mask_light` gave it (0 for a plan with no mask pose).
    pub(crate) mask_light: f32,
}

fn draw_of(draw: RegionDraw) -> Draw {
    match draw {
        RegionDraw::AsStyle => Draw::AsStyle,
        RegionDraw::Mask(slot) => Draw::Mask(slot),
        RegionDraw::Blur => Draw::Blur,
    }
}

/// The clip index `frame`'s corner tags agree on.
pub(crate) fn index_of(frame: &Frame<'_>) -> Option<u16> {
    let last = frame.size().height().checked_sub(1)?;
    let patterns = tag::row_patterns(frame.row(0)?, frame.row(last)?)?;
    match tag::read_corners(&patterns) {
        Corners::Index { index, .. } => Some(index),
        Corners::Disagree | Corners::Unreadable => None,
    }
}

/// What the cover wrapper records of call `sequence` before the inner
/// call; allocates nothing.
pub(crate) fn compose_of(input: &CoverInput<'_>, sequence: u64) -> Compose {
    let regions = input.regions();
    let mut listed = [None; MOST_REGIONS];
    for (slot, region) in listed.iter_mut().zip(regions) {
        *slot = Some(RegionPlan {
            track: region.track().map(|track| track.0),
            draw: draw_of(region.draw()),
        });
    }
    Compose {
        sequence,
        planned: index_of(&input.frame()),
        policy: input.policy(),
        stand: input.stand(),
        regions: u8::try_from(regions.len()).unwrap_or(u8::MAX),
        listed,
        inner_error: false,
        matte: None,
        mask_light: input.mask_light(),
    }
}

/// The cover calls that returned, in call order, in a table reserved
/// before the run; the output thread never makes it grow.
#[derive(Debug)]
pub(crate) struct Composes {
    calls: Vec<Compose>,
    /// Calls that returned (a call that panicked never does).
    returned: u64,
    inner_errors: u64,
    /// Records not kept because the table was full, and marks not written
    /// because the call's number does not fit 16 bits.
    overflow: u64,
}

impl Composes {
    pub(crate) fn with_capacity(capacity: usize) -> Composes {
        Composes {
            calls: Vec::with_capacity(capacity),
            returned: 0,
            inner_errors: 0,
            overflow: 0,
        }
    }

    /// Records one returned call; a full table or a number past 16 bits
    /// counts an overflow, and a full table drops the record.
    pub(crate) fn record(&mut self, compose: Compose) {
        self.returned += 1;
        self.inner_errors += u64::from(compose.inner_error);
        let unmarked = !compose.inner_error && u16::try_from(compose.sequence).is_err();
        self.overflow += u64::from(unmarked);
        if self.calls.len() < self.calls.capacity() {
            self.calls.push(compose);
        } else {
            self.overflow += 1;
        }
    }

    pub(crate) fn calls(&self) -> &[Compose] {
        &self.calls
    }

    /// The counts, with `entered`, the calls begun.
    pub(crate) fn counts(&self, entered: u64) -> Calls {
        Calls {
            entered,
            returned: self.returned,
            inner_errors: self.inner_errors,
            overflow: self.overflow,
            refusal_failed: 0,
        }
    }
}

/// How many cover calls were begun and returned, and what went wrong.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Calls {
    pub(crate) entered: u64,
    pub(crate) returned: u64,
    pub(crate) inner_errors: u64,
    pub(crate) overflow: u64,
    /// Injected cover errors the real cover did not refuse (`fault.rs`).
    pub(crate) refusal_failed: u64,
}

/// What `LandmarkCrop::parts()` returns (public under `garim-vision`'s
/// `test-hooks`): the centre, the size and the unit vector of the crop's
/// x-axis, in frame pixels. Kept in memory for the current frame only
/// (cleared when the detector wrapper is given the next frame, and before
/// the tables reach the report), never printed.
pub(crate) type CropParts = ([f32; 2], [f32; 2], [f32; 2]);

/// One landmark run of a frame: its crop and whether the model said
/// present.
#[derive(Clone, Copy)]
struct Run {
    parts: CropParts,
    present: bool,
}

/// The landmark runs of ONE frame, keyed to it by the clip index the
/// detector wrapper stored: runs of another frame are never paired, so a
/// frame whose gate was never called (a panic after its runs) cannot lend
/// its runs to the next one. The product makes at most one run per target
/// and at most [`MAX_FOLLOWED`] targets a frame, in the targets' order, and
/// calls the gate afterwards in the same order for exactly the runs whose
/// presence logit was above 0 (`follow_targets` in
/// `garim-vision/src/landmarks/follow.rs`, `answers` in
/// `garim-app/src/pipeline/inference.rs`): so the k-th present run of a
/// frame is its k-th gate call.
pub(crate) struct Runs {
    frame: u32,
    runs: [Option<Run>; MAX_FOLLOWED],
    /// The next run a gate call may pair with.
    next: usize,
}

/// Prints no crop part: a crop is where a face is.
impl std::fmt::Debug for Runs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Runs").finish_non_exhaustive()
    }
}

impl Runs {
    /// A table for no frame (`u32::MAX` is the unreadable index, never
    /// stored).
    pub(crate) fn new() -> Runs {
        Runs {
            frame: u32::MAX,
            runs: [None; MAX_FOLLOWED],
            next: 0,
        }
    }

    /// Keeps a run of `frame`, clearing a table kept for another frame
    /// first; `false` when the frame already has [`MAX_FOLLOWED`] runs.
    pub(crate) fn record(&mut self, frame: u32, parts: CropParts, present: bool) -> bool {
        if self.frame != frame {
            *self = Runs {
                frame,
                ..Runs::new()
            };
        }
        let Some(free) = self.runs.iter_mut().find(|run| run.is_none()) else {
            return false;
        };
        *free = Some(Run { parts, present });
        true
    }

    /// Whether no run is kept, for the tests that the crops do not outlive
    /// their frame.
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.runs.iter().all(Option::is_none)
    }

    /// The crop of the next present run of `frame` not yet paired, in the
    /// order the runs were made; `None` when the table is another frame's
    /// or has none left.
    pub(crate) fn pair(&mut self, frame: u32) -> Option<CropParts> {
        if self.frame != frame {
            return None;
        }
        let rest = self.runs.get(self.next..)?;
        let (at, run) = rest
            .iter()
            .enumerate()
            .find_map(|(at, run)| run.filter(|run| run.present).map(|run| (at, run)))?;
        self.next += at + 1;
        Some(run.parts)
    }
}

/// The parts of the crop `detection_crop` (`garim-vision/src/landmarks/follow.rs`)
/// makes for `track`: the same `f32` expressions in the same order, then
/// what `LandmarkCrop::from_vector` (`garim-vision/src/landmarks.rs`) does
/// with the eye line, so the numbers are bit for bit the product's (Rust
/// fuses no multiply-add). `None` where the product makes no detection
/// crop; the range checks of `LandmarkCrop::new` are left out, since a crop
/// they refuse is never run and so never compared.
fn detection_parts(track: &FaceTrack) -> Option<CropParts> {
    let Observation::Detected(landmarks) = track.observation() else {
        return None;
    };
    let rect = track.rect();
    let (x, y) = (rect.x as f32, rect.y as f32);
    let (width, height) = (rect.width as f32, rect.height as f32);
    let centre = [x + 0.5 * width, y + 0.5 * height];
    let (right, left) = (landmarks.right_eye, landmarks.left_eye);
    let eyes = [
        left.x as f32 - right.x as f32,
        left.y as f32 - right.y as f32,
    ];
    let apart = eyes[0] * eyes[0] + eyes[1] * eyes[1] >= 1.0;
    let [x, y] = if apart { eyes } else { [1.0, 0.0] };
    let length = (x * x + y * y).sqrt();
    if !(length.is_finite() && length >= 1e-6) {
        return None;
    }
    let size = [CROP_SCALE * width, CROP_SCALE * height];
    Some((centre, size, [x / length, y / length]))
}

/// The product's `CROP_SCALE` in `follow.rs` (private there).
const CROP_SCALE: f32 = 1.5;

/// Where a run's crop came from: `Detection` exactly when its parts equal
/// the detection crop of `track`, the track the gate was asked about after
/// that run. A tracked crop equal bit for bit to the detection crop cannot
/// arise from the product's own arithmetic except by construction in a
/// test.
pub(crate) fn source_of(parts: CropParts, track: &FaceTrack) -> CropSource {
    if detection_parts(track) == Some(parts) {
        CropSource::Detection
    } else {
        CropSource::Tracked
    }
}

/// The crops' sources the gate recorded, as counts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Crops {
    pub(crate) detection: u64,
    pub(crate) tracked: u64,
    /// Gate calls on a frame whose index did not read, and runs beyond
    /// [`MAX_FOLLOWED`] in a frame.
    pub(crate) unrecorded: u64,
    /// Gate calls with no present run of their frame left to pair with:
    /// the order the pairing rests on did not hold.
    pub(crate) unpaired: u64,
}

/// One gate call: the track, the product's verdict, whether the
/// nose-and-mouth test refused a face `mask_ready` alone would have kept,
/// and its crop's source (`None`: no run to pair with).
type Verdict = (u32, Readiness, bool, Option<CropSource>);

/// The gate's verdicts, by the capture frame they were asked in: at most
/// two tracks each, in a table sized to the clip before the run; with the
/// current frame's landmark runs, which give each verdict its crop's
/// source. One table behind one lock, written by the inference thread.
#[derive(Debug)]
pub(crate) struct Verdicts {
    frames: Vec<[Option<Verdict>; MOST_VERDICTS]>,
    /// Verdicts with no room or no readable frame index.
    pub(crate) unrecorded: u64,
    pub(crate) runs: Runs,
    pub(crate) crops: Crops,
}

impl Verdicts {
    pub(crate) fn with_frames(frames: usize) -> Verdicts {
        Verdicts {
            frames: vec![[None; MOST_VERDICTS]; frames],
            unrecorded: 0,
            runs: Runs::new(),
            crops: Crops::default(),
        }
    }

    /// Keeps `track`'s verdict, nose refusal and crop source in `frame` if
    /// there is room.
    pub(crate) fn record(
        &mut self,
        frame: u32,
        track: u32,
        readiness: Readiness,
        nose_refused: bool,
        source: Option<CropSource>,
    ) {
        let free = usize::try_from(frame)
            .ok()
            .and_then(|frame| self.frames.get_mut(frame))
            .and_then(|slots| slots.iter_mut().find(|slot| slot.is_none()));
        match free {
            Some(slot) => *slot = Some((track, readiness, nose_refused, source)),
            None => self.unrecorded += 1,
        }
    }

    /// `track`'s verdict, nose refusal and crop source in `frame`, if the
    /// gate was asked.
    pub(crate) fn of(
        &self,
        frame: u16,
        track: u32,
    ) -> Option<(Readiness, bool, Option<CropSource>)> {
        self.frames
            .get(usize::from(frame))?
            .iter()
            .flatten()
            .find(|(asked, _, _, _)| *asked == track)
            .map(|(_, readiness, refused, source)| (*readiness, *refused, *source))
    }

    /// A landmark run of `frame` that returned; the unreadable index keeps
    /// nothing (its gate calls are counted unrecorded).
    pub(crate) fn run(&mut self, frame: u32, parts: CropParts, present: bool) {
        if frame != u32::MAX && !self.runs.record(frame, parts, present) {
            self.crops.unrecorded += 1;
        }
    }

    /// A gate call on `frame` about `track`: paired with the frame's next
    /// present run, its source counted and kept with the verdict and
    /// whether the nose-and-mouth test refused the face.
    pub(crate) fn gate(
        &mut self,
        frame: u32,
        track: &FaceTrack,
        readiness: Readiness,
        nose_refused: bool,
    ) {
        let source = if frame == u32::MAX {
            self.crops.unrecorded += 1;
            None
        } else {
            self.runs.pair(frame).map(|parts| source_of(parts, track))
        };
        match source {
            Some(CropSource::Detection) => self.crops.detection += 1,
            Some(CropSource::Tracked) => self.crops.tracked += 1,
            None if frame != u32::MAX => self.crops.unpaired += 1,
            None => {}
        }
        self.record(frame, track.id().0, readiness, nose_refused, source);
    }
}

/// What `detect` did with one clip frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Detected {
    /// Begun and never returned: the detector panicked.
    Entered,
    Error,
    /// The detections it returned, at most [`MOST_DETECTIONS`].
    Count(u8),
}

/// A slot's codes: 0 never put to the detector, then these, then
/// `FIRST_COUNT + n` for `n` detections.
const ENTERED: u8 = 1;
const ERROR: u8 = 2;
const FIRST_COUNT: u8 = 3;

/// The detections a slot can count; more are counted as this many.
pub(crate) const MOST_DETECTIONS: u8 = u8::MAX - FIRST_COUNT;

impl Detected {
    /// `found` detections, saturating at [`MOST_DETECTIONS`].
    pub(crate) fn count(found: usize) -> Detected {
        Detected::Count(u8::try_from(found).map_or(MOST_DETECTIONS, |n| n.min(MOST_DETECTIONS)))
    }

    fn code(self) -> u8 {
        match self {
            Detected::Entered => ENTERED,
            Detected::Error => ERROR,
            Detected::Count(n) => FIRST_COUNT + n.min(MOST_DETECTIONS),
        }
    }

    fn of_code(code: u8) -> Option<Detected> {
        match code {
            0 => None,
            ENTERED => Some(Detected::Entered),
            ERROR => Some(Detected::Error),
            n => Some(Detected::Count(n - FIRST_COUNT)),
        }
    }
}

/// What the detector wrapper writes on the inference thread, by clip
/// index: one atomic slot per frame, sized to the clip before the run, so
/// a call takes no lock and allocates nothing. A detached inference thread
/// may still write after the stop; [`DetectTable::copy`] is taken once.
pub(crate) struct DetectTable {
    slots: Vec<AtomicU8>,
    /// Calls on a frame whose index did not read or has no slot.
    unrecorded: AtomicU64,
    /// Calls on a frame whose slot was already written.
    twice: AtomicU64,
}

impl DetectTable {
    pub(crate) fn with_frames(frames: usize) -> DetectTable {
        DetectTable {
            slots: (0..frames).map(|_| AtomicU8::new(0)).collect(),
            unrecorded: AtomicU64::new(0),
            twice: AtomicU64::new(0),
        }
    }

    fn slot(&self, index: u32) -> Option<&AtomicU8> {
        self.slots.get(usize::try_from(index).ok()?)
    }

    /// Before the inner call on frame `index` (`u32::MAX`: unreadable): a
    /// call that never returns leaves its frame [`Detected::Entered`].
    pub(crate) fn enter(&self, index: u32) {
        match self.slot(index) {
            Some(slot) => {
                // A counter is written only on this fault, so an ordinary
                // call stays at the writes the header names.
                if slot.swap(ENTERED, Ordering::Relaxed) != 0 {
                    self.twice.fetch_add(1, Ordering::Relaxed);
                }
            }
            None => {
                self.unrecorded.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// After the inner call returned; a frame without a slot was counted
    /// by [`DetectTable::enter`].
    pub(crate) fn finish(&self, index: u32, outcome: Detected) {
        if let Some(slot) = self.slot(index) {
            slot.store(outcome.code(), Ordering::Relaxed);
        }
    }

    /// A plain copy, for the report.
    pub(crate) fn copy(&self) -> Detects {
        Detects {
            frames: self
                .slots
                .iter()
                .map(|slot| Detected::of_code(slot.load(Ordering::Relaxed)))
                .collect(),
            unrecorded: self.unrecorded.load(Ordering::Relaxed),
            twice: self.twice.load(Ordering::Relaxed),
        }
    }
}

/// The detect table, copied once after the stop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Detects {
    frames: Vec<Option<Detected>>,
    pub(crate) unrecorded: u64,
    pub(crate) twice: u64,
}

impl Detects {
    /// What `detect` did with clip frame `frame`; `None`: never put to it.
    pub(crate) fn of(&self, frame: usize) -> Option<Detected> {
        self.frames.get(frame).copied().flatten()
    }
}

/// What the join needs of one sent row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RowFacts {
    pub(crate) resent: bool,
    pub(crate) policy: PolicyOutput,
    pub(crate) fallback: Option<Fallback>,
    /// The mark, if it reads.
    pub(crate) mark: Option<u16>,
}

impl RowFacts {
    /// Whether a cover call made this frame: every non-neutral frame, and a
    /// neutral one only when the cover's draw was refused after it ran.
    pub(crate) fn has_compose(&self) -> bool {
        self.policy != PolicyOutput::Neutral
            || matches!(self.fallback, Some(Fallback::CoverFailed(_)))
    }

    fn cover_failed(&self) -> bool {
        matches!(self.fallback, Some(Fallback::CoverFailed(_)))
    }
}

/// A row's compose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Joined {
    /// A send no cover call made (or a lost record).
    None,
    /// The index into the compose table.
    Compose(usize),
    /// A send a cover call made, but which one cannot be told.
    Unknown,
}

/// For each row (`None`: a lost record), the compose it came from; see the
/// module's doc. `entered` is the number of cover calls begun.
pub(crate) fn join(rows: &[Option<RowFacts>], composes: &[Compose], entered: u64) -> Vec<Joined> {
    let mut joined = Vec::with_capacity(rows.len());
    // Unmarked CoverFailed rows since the last marked row, and the first
    // call number after that row.
    let mut pending = Vec::new();
    let mut next = 0;
    for (at, facts) in rows.iter().enumerate() {
        let Some(facts) = facts.filter(RowFacts::has_compose) else {
            joined.push(Joined::None);
            continue;
        };
        match facts.mark.map(u64::from) {
            Some(mark) => {
                joined.push(by_sequence(composes, mark));
                // A resend repeats an earlier frame's mark: no new call.
                if !facts.resent {
                    place(&mut joined, &mut pending, next..mark, composes);
                    // A stray lower mark must not rewind the count.
                    next = next.max(mark + 1);
                }
            }
            // A frame sent again whose original had no mark.
            None if facts.resent => joined.push(Joined::None),
            None if facts.cover_failed() => {
                joined.push(Joined::Unknown);
                pending.push(at);
            }
            None => joined.push(Joined::Unknown),
        }
    }
    place(&mut joined, &mut pending, next..entered, composes);
    joined
}

/// The record of call `sequence`; a call that panicked has none.
fn by_sequence(composes: &[Compose], sequence: u64) -> Joined {
    composes
        .binary_search_by_key(&sequence, |compose| compose.sequence)
        .map_or(Joined::Unknown, Joined::Compose)
}

/// Gives the `pending` rows the calls `between`, in order, when they are as
/// many; otherwise leaves them all unknown.
fn place(
    joined: &mut [Joined],
    pending: &mut Vec<usize>,
    between: std::ops::Range<u64>,
    composes: &[Compose],
) {
    if between.end.saturating_sub(between.start) == pending.len() as u64 {
        for (&row, sequence) in pending.iter().zip(between) {
            if let Some(slot) = joined.get_mut(row) {
                *slot = by_sequence(composes, sequence);
            }
        }
    }
    pending.clear();
}

#[cfg(test)]
mod tests {
    use garim_core::test_support::fixed_generation;
    use garim_core::{
        CaptureTime, FaceLandmarks, FaceLostSetting, FrameBuffer, FrameSize, LandmarkPoint,
        MESH_POINTS, MeshPoint, PixelFormat, PixelRect, Recovery, Stage, StageError, TrackId,
    };
    use garim_vision::{Followed, LandmarkCrop, LandmarkFollower, MAX_FOLLOWED};

    use super::*;

    const COVERED: PolicyOutput = PolicyOutput::Covered;
    const FAILED: Fallback = Fallback::CoverFailed(StageError {
        stage: Stage::Render,
        recovery: Recovery::Retry,
    });

    fn compose(sequence: u64) -> Compose {
        Compose {
            sequence,
            planned: u16::try_from(sequence).ok(),
            policy: COVERED,
            stand: None,
            regions: 0,
            listed: [None; MOST_REGIONS],
            inner_error: false,
            matte: None,
            mask_light: 0.0,
        }
    }

    fn marked(mark: u16) -> Option<RowFacts> {
        Some(RowFacts {
            resent: false,
            policy: COVERED,
            fallback: None,
            mark: Some(mark),
        })
    }

    fn neutral(fallback: Option<Fallback>) -> Option<RowFacts> {
        Some(RowFacts {
            resent: false,
            policy: PolicyOutput::Neutral,
            fallback,
            mark: None,
        })
    }

    fn failed() -> Option<RowFacts> {
        neutral(Some(FAILED))
    }

    fn table(sequences: impl IntoIterator<Item = u64>) -> Vec<Compose> {
        sequences.into_iter().map(compose).collect()
    }

    #[test]
    fn a_marked_row_joins_its_compose() {
        // Call 1 panicked: no record, so the record of call 2 is at index 1.
        let composes = table([0, 2]);
        let joined = join(&[marked(0), marked(2)], &composes, 3);
        assert_eq!(joined, [Joined::Compose(0), Joined::Compose(1)]);
    }

    #[test]
    fn a_resend_joins_the_compose_it_repeats() {
        let composes = table([0, 1]);
        let again = marked(0).map(|facts| RowFacts {
            resent: true,
            ..facts
        });
        let joined = join(&[marked(0), marked(1), again], &composes, 2);
        assert_eq!(joined[2], Joined::Compose(0));
    }

    #[test]
    fn a_neutral_row_without_a_fallback_and_a_refusal_have_no_compose() {
        let composes = table([0]);
        let rows = [
            neutral(None),
            neutral(Some(Fallback::NeutralPolicy)),
            marked(0),
            None,
        ];
        assert_eq!(
            join(&rows, &composes, 1),
            [Joined::None, Joined::None, Joined::Compose(0), Joined::None]
        );
    }

    #[test]
    fn cover_failed_rows_join_the_unmarked_composes_between_their_neighbours() {
        let composes = table(0..7);
        let rows = [
            failed(),  // compose 0, before the first marked row
            marked(1), //
            failed(),  // compose 2
            marked(3), //
            failed(),  // compose 4
            failed(),  // compose 5, two in a row
            marked(6), //
        ];
        let joined = join(&rows, &composes, 7);
        let expected = [0, 1, 2, 3, 4, 5, 6].map(Joined::Compose);
        assert_eq!(joined, expected);
        let after = join(&[marked(0), failed()], &table(0..2), 2);
        assert_eq!(after, [Joined::Compose(0), Joined::Compose(1)]);
    }

    #[test]
    fn a_mark_lower_than_an_earlier_one_does_not_rewind_the_count() {
        // After mark 3, a stray mark 1 must not make calls 2 and 3 look
        // unaccounted: the one unmarked row after it is call 4.
        let joined = join(&[marked(3), marked(1), failed()], &table(0..5), 5);
        assert_eq!(joined[2], Joined::Compose(4));
    }

    #[test]
    fn unmarked_rows_that_do_not_match_the_compose_count_are_unknown() {
        let composes = table(0..4);
        // Two unmarked rows for one compose between marks 0 and 2.
        let rows = [marked(0), failed(), failed(), marked(2), marked(3)];
        let joined = join(&rows, &composes, 4);
        assert_eq!(joined[1..3], [Joined::Unknown, Joined::Unknown]);
        assert_eq!(joined[3], Joined::Compose(2));
        // One unmarked row for two composes after the last mark.
        let joined = join(&[marked(0), failed()], &table(0..3), 3);
        assert_eq!(joined[1], Joined::Unknown);
    }

    #[test]
    fn a_composed_row_without_a_mark_is_unknown() {
        let unmarked = marked(0).map(|facts| RowFacts {
            mark: None,
            ..facts
        });
        let freeze = PolicyOutput::FaceNotFound(FaceLostSetting::Freeze);
        let unmarked_freeze = unmarked.map(|facts| RowFacts {
            policy: freeze,
            ..facts
        });
        let joined = join(&[unmarked, unmarked_freeze, marked(9)], &table(0..2), 2);
        assert_eq!(joined, [Joined::Unknown; 3]);
    }

    #[test]
    fn a_full_table_counts_an_overflow_and_does_not_grow() {
        let mut composes = Composes::with_capacity(2);
        let room = composes.calls.capacity();
        for sequence in 0..=room as u64 {
            composes.record(compose(sequence));
        }
        assert_eq!(composes.calls().len(), room);
        assert_eq!(composes.calls.capacity(), room);
        let counts = composes.counts(room as u64 + 1);
        assert_eq!((counts.returned, counts.overflow), (room as u64 + 1, 1));
        let mut wide = Composes::with_capacity(4);
        wide.record(compose(u64::from(u16::MAX) + 1));
        wide.record(Compose {
            inner_error: true,
            ..compose(0)
        });
        let counts = wide.counts(2);
        assert_eq!((counts.overflow, counts.inner_errors), (1, 1));
    }

    #[test]
    fn the_detect_table_keeps_each_outcome_by_its_frame() {
        let table = DetectTable::with_frames(4);
        table.enter(1);
        table.finish(1, Detected::count(2));
        table.enter(2);
        table.finish(2, Detected::Error);
        table.enter(3);
        let detects = table.copy();
        assert_eq!(detects.of(0), None);
        assert_eq!(detects.of(1), Some(Detected::Count(2)));
        assert_eq!(detects.of(2), Some(Detected::Error));
        assert_eq!(detects.of(3), Some(Detected::Entered));
        assert_eq!(detects.of(4), None);
        assert_eq!((detects.unrecorded, detects.twice), (0, 0));
    }

    #[test]
    fn a_detect_outside_the_table_or_unreadable_is_unrecorded() {
        let table = DetectTable::with_frames(2);
        table.enter(u32::MAX);
        table.finish(u32::MAX, Detected::count(1));
        table.enter(2);
        table.finish(2, Detected::count(1));
        let detects = table.copy();
        assert_eq!((detects.unrecorded, detects.twice), (2, 0));
        assert_eq!((detects.of(0), detects.of(1)), (None, None));
    }

    #[test]
    fn a_frame_put_to_the_detector_twice_is_counted() {
        let table = DetectTable::with_frames(2);
        table.enter(1);
        table.finish(1, Detected::count(0));
        table.enter(1);
        table.finish(1, Detected::count(1));
        let detects = table.copy();
        assert_eq!(detects.twice, 1);
        assert_eq!(detects.of(1), Some(Detected::Count(1)));
    }

    #[test]
    fn a_detection_count_saturates_at_the_slots_top() {
        assert_eq!(Detected::count(251), Detected::Count(251));
        assert_eq!(Detected::count(252), Detected::Count(MOST_DETECTIONS));
        assert_eq!(Detected::count(100_000), Detected::Count(MOST_DETECTIONS));
        let table = DetectTable::with_frames(1);
        table.enter(0);
        table.finish(0, Detected::count(9_999));
        assert_eq!(table.copy().of(0), Some(Detected::Count(252)));
    }

    const READY: Readiness = Readiness {
        ready: true,
        ready_to_start: false,
    };

    #[test]
    fn verdicts_keep_two_tracks_per_frame_and_count_the_rest() {
        let mut verdicts = Verdicts::with_frames(3);
        verdicts.record(1, 7, READY, false, None);
        verdicts.record(1, 8, READY, true, Some(CropSource::Tracked));
        verdicts.record(1, 9, READY, false, None);
        verdicts.record(u32::MAX, 7, READY, false, None);
        let tracked = Some(CropSource::Tracked);
        assert_eq!(verdicts.of(1, 8), Some((READY, true, tracked)));
        assert_eq!(verdicts.of(1, 7), Some((READY, false, None)));
        assert_eq!(verdicts.of(1, 9), None);
        assert_eq!(verdicts.of(0, 7), None);
        assert_eq!(verdicts.unrecorded, 2);
    }

    #[test]
    fn draw_of_keeps_the_slot() {
        assert_eq!(
            draw_of(RegionDraw::Mask(Slot::Second)),
            Draw::Mask(Slot::Second)
        );
        assert_eq!(
            draw_of(RegionDraw::Mask(Slot::First)),
            Draw::Mask(Slot::First)
        );
    }

    fn point(x: i32, y: i32) -> LandmarkPoint {
        LandmarkPoint { x, y }
    }

    /// A track detected in its frame at `rect`, its eyes at `right` and
    /// `left` (the other three points do not matter to the crop).
    fn detected(id: u32, rect: PixelRect, right: LandmarkPoint, left: LandmarkPoint) -> FaceTrack {
        let landmarks = FaceLandmarks {
            right_eye: right,
            left_eye: left,
            nose_tip: right,
            mouth_right: right,
            mouth_left: left,
        };
        FaceTrack::new(TrackId(id), rect, 0.9, Observation::Detected(landmarks)).unwrap()
    }

    fn rect(x: i32, y: i32, width: u32, height: u32) -> PixelRect {
        PixelRect {
            x,
            y,
            width,
            height,
        }
    }

    /// Crop parts that are not a detection crop of any track used here.
    fn other_parts(n: f32) -> CropParts {
        ([n, n], [10.0, 10.0], [1.0, 0.0])
    }

    #[test]
    fn a_crop_of_the_tracks_box_is_detection_and_any_other_is_tracked() {
        // Eyes on one pixel: the product's crop is then upright, which a
        // crop built here with `LandmarkCrop::new` can equal.
        let track = detected(1, rect(2, 3, 10, 20), point(6, 9), point(6, 9));
        let parts = LandmarkCrop::new([7.0, 13.0], [15.0, 30.0], 0.0)
            .unwrap()
            .parts();
        assert_eq!(source_of(parts, &track), CropSource::Detection);
        let ([x, y], size, turn) = parts;
        let one_ulp_off = ([f32::from_bits(x.to_bits() + 1), y], size, turn);
        assert_eq!(source_of(one_ulp_off, &track), CropSource::Tracked);
        assert_eq!(source_of(other_parts(7.0), &track), CropSource::Tracked);
        let predicted = FaceTrack::new(
            TrackId(1),
            rect(2, 3, 10, 20),
            0.9,
            Observation::Predicted {
                lost_for: std::time::Duration::from_millis(10),
            },
        )
        .unwrap();
        assert_eq!(source_of(parts, &predicted), CropSource::Tracked);
    }

    /// The landmark points a run writes: a 30-wide grid, so the follower's
    /// next crop is valid (points 33 and 263 lie apart).
    fn grid(points: &mut [MeshPoint; MESH_POINTS]) {
        for (i, point) in points.iter_mut().enumerate() {
            *point = MeshPoint {
                x: 100.0 + (i % 30) as f32,
                y: 100.0 + (i / 30) as f32,
                z: 0.0,
            };
        }
    }

    #[test]
    fn the_mirror_matches_the_followers_own_crops() {
        // Tilted eyes and an odd box: the product's crop is turned by the
        // eye line, so a mirror that leaves out any step disagrees.
        let track = detected(4, rect(-3, 7, 33, 41), point(10, 20), point(40, 31));
        let size = FrameSize::new(64, 64).unwrap();
        let buffer = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
        let mut follower = LandmarkFollower::new();
        let zero = MeshPoint {
            x: 0.0,
            y: 0.0,
            z: 0.0,
        };
        let mut out = [[zero; MESH_POINTS]; MAX_FOLLOWED];
        let mut crops = Vec::new();
        let mut followed = Vec::new();
        for (n, ms) in [(1, 0), (2, 33)] {
            let time = CaptureTime::from_duration(std::time::Duration::from_millis(ms));
            let stamp = buffer.frame(fixed_generation(1), n, time).stamp();
            let run = |crop: LandmarkCrop, points: &mut [MeshPoint; MESH_POINTS]| {
                crops.push(crop.parts());
                grid(points);
                Ok(1.0)
            };
            let results = follower.follow(stamp, &[&track], run, &mut out).unwrap();
            followed.push(results[0]);
        }
        let landmarks = |source| Some(Followed::Landmarks(source));
        assert_eq!(
            followed,
            [
                landmarks(CropSource::Detection),
                landmarks(CropSource::Tracked)
            ]
        );
        assert_eq!(crops.len(), 2);
        assert_eq!(source_of(crops[0], &track), CropSource::Detection);
        assert_eq!(source_of(crops[1], &track), CropSource::Tracked);
    }

    #[test]
    fn the_pairing_skips_a_run_that_was_not_present() {
        let mut runs = Runs::new();
        runs.record(5, other_parts(1.0), false);
        runs.record(5, other_parts(2.0), true);
        assert_eq!(runs.pair(5), Some(other_parts(2.0)));
        assert_eq!(runs.pair(5), None);
    }

    #[test]
    fn two_present_runs_pair_in_order() {
        let mut runs = Runs::new();
        runs.record(5, other_parts(1.0), true);
        runs.record(5, other_parts(2.0), true);
        assert_eq!(runs.pair(5), Some(other_parts(1.0)));
        assert_eq!(runs.pair(5), Some(other_parts(2.0)));
        assert_eq!(runs.pair(5), None);
    }

    #[test]
    fn runs_of_an_earlier_frame_are_not_paired_with_this_frames_gate_calls() {
        // Frame 5's runs were recorded and its gate never called (a panic
        // after the run): frame 6's gate call must not take them.
        let mut verdicts = Verdicts::with_frames(8);
        verdicts.run(5, other_parts(1.0), true);
        let track = detected(3, rect(2, 3, 10, 20), point(6, 9), point(6, 9));
        verdicts.gate(6, &track, READY, false);
        assert_eq!(verdicts.of(6, 3), Some((READY, false, None)));
        assert_eq!(
            verdicts.crops,
            Crops {
                unpaired: 1,
                ..Crops::default()
            }
        );
        // A run of frame 6 then starts frame 6's table afresh.
        verdicts.run(6, other_parts(2.0), true);
        verdicts.gate(6, &track, READY, false);
        assert_eq!(verdicts.crops.tracked, 1);
    }

    #[test]
    fn a_third_run_is_unrecorded() {
        let mut verdicts = Verdicts::with_frames(8);
        for n in 0..3 {
            verdicts.run(5, other_parts(n as f32), true);
        }
        assert_eq!(verdicts.crops.unrecorded, 1);
        assert_eq!(verdicts.runs.pair(5), Some(other_parts(0.0)));
        assert_eq!(verdicts.runs.pair(5), Some(other_parts(1.0)));
        assert_eq!(verdicts.runs.pair(5), None);
    }

    #[test]
    fn an_unreadable_index_is_unrecorded_not_unpaired() {
        let mut verdicts = Verdicts::with_frames(8);
        verdicts.run(u32::MAX, other_parts(1.0), true);
        let track = detected(3, rect(2, 3, 10, 20), point(6, 9), point(6, 9));
        verdicts.gate(u32::MAX, &track, READY, false);
        assert_eq!(
            verdicts.crops,
            Crops {
                unrecorded: 1,
                ..Crops::default()
            }
        );
        // The run of the unreadable frame was not stored either.
        assert_eq!(verdicts.runs.pair(u32::MAX), None);
    }

    #[test]
    fn the_gate_counts_each_source_it_pairs() {
        let mut verdicts = Verdicts::with_frames(8);
        let track = detected(3, rect(2, 3, 10, 20), point(6, 9), point(6, 9));
        let detection = LandmarkCrop::new([7.0, 13.0], [15.0, 30.0], 0.0)
            .unwrap()
            .parts();
        verdicts.run(2, detection, true);
        verdicts.gate(2, &track, READY, true);
        assert_eq!(
            verdicts.of(2, 3),
            Some((READY, true, Some(CropSource::Detection)))
        );
        assert_eq!(
            verdicts.crops,
            Crops {
                detection: 1,
                ..Crops::default()
            }
        );
    }
}
