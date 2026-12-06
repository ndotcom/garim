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
use garim_core::{CoverInput, Fallback, Frame, PolicyOutput, RegionDraw};

use crate::tag::{self, Corners};

/// Regions listed per compose; more are counted.
pub(crate) const MOST_REGIONS: usize = 4;

/// Tracks whose gate verdict is kept per capture frame: the pipeline
/// follows at most two faces' landmarks.
const MOST_VERDICTS: usize = 2;

/// How the plan asked a region to be drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Draw {
    AsStyle,
    Mask,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Compose {
    /// The call's number, from 0: the mark it writes.
    pub(crate) sequence: u64,
    /// The input frame's clip index (its corner tags), `None` if they do
    /// not read.
    pub(crate) planned: Option<u16>,
    pub(crate) policy: PolicyOutput,
    /// The plan carried a stand request.
    pub(crate) stand_asked: bool,
    /// Every region of the plan, saturating.
    pub(crate) regions: u8,
    pub(crate) listed: [Option<RegionPlan>; MOST_REGIONS],
    /// The inner cover returned `Err`; no mark was written.
    pub(crate) inner_error: bool,
}

fn draw_of(draw: RegionDraw) -> Draw {
    match draw {
        RegionDraw::AsStyle => Draw::AsStyle,
        RegionDraw::Mask(_) => Draw::Mask,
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
        stand_asked: input.stand().is_some(),
        regions: u8::try_from(regions.len()).unwrap_or(u8::MAX),
        listed,
        inner_error: false,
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

/// The gate's verdicts, by the capture frame they were asked in: at most
/// two tracks each, in a table sized to the clip before the run.
#[derive(Debug)]
pub(crate) struct Verdicts {
    frames: Vec<[Option<(u32, Readiness)>; MOST_VERDICTS]>,
    /// Verdicts with no room or no readable frame index.
    pub(crate) unrecorded: u64,
}

impl Verdicts {
    pub(crate) fn with_frames(frames: usize) -> Verdicts {
        Verdicts {
            frames: vec![[None; MOST_VERDICTS]; frames],
            unrecorded: 0,
        }
    }

    /// Keeps `track`'s verdict in `frame` if there is room.
    pub(crate) fn record(&mut self, frame: u32, track: u32, readiness: Readiness) {
        let free = usize::try_from(frame)
            .ok()
            .and_then(|frame| self.frames.get_mut(frame))
            .and_then(|slots| slots.iter_mut().find(|slot| slot.is_none()));
        match free {
            Some(slot) => *slot = Some((track, readiness)),
            None => self.unrecorded += 1,
        }
    }

    /// `track`'s verdict in `frame`, if the gate was asked.
    pub(crate) fn of(&self, frame: u16, track: u32) -> Option<Readiness> {
        self.frames
            .get(usize::from(frame))?
            .iter()
            .flatten()
            .find(|(asked, _)| *asked == track)
            .map(|(_, readiness)| *readiness)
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
    use garim_core::{FaceLostSetting, Recovery, Stage, StageError};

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
            stand_asked: false,
            regions: 0,
            listed: [None; MOST_REGIONS],
            inner_error: false,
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

    #[test]
    fn verdicts_keep_two_tracks_per_frame_and_count_the_rest() {
        let ready = Readiness {
            ready: true,
            ready_to_start: false,
        };
        let mut verdicts = Verdicts::with_frames(3);
        verdicts.record(1, 7, ready);
        verdicts.record(1, 8, ready);
        verdicts.record(1, 9, ready);
        verdicts.record(u32::MAX, 7, ready);
        assert_eq!(verdicts.of(1, 8), Some(ready));
        assert_eq!(verdicts.of(1, 9), None);
        assert_eq!(verdicts.of(0, 7), None);
        assert_eq!(verdicts.unrecorded, 2);
    }
}
