// SPDX-License-Identifier: GPL-3.0-or-later
//! Faults injected on purpose by clip frame number, so a run can show what
//! the product sends when a stage fails. Each stage's faults are a table
//! made before the run, sorted by frame, each entry with a flag set the one
//! time it fires; the tables are shared in an `Arc`, so a wrapper rebuilt
//! after a panic and the report read the same flags. Looking one up is a
//! binary search and one atomic swap: no allocation, no lock.
//!
//! The detector's and the landmarker's faults are returned in place of the
//! real call, with the error value the product's own stage returns: every
//! precedent fails instead of doing the work. The Linux kernel's failslab
//! returns NULL before allocating (`mm/slub.c`), and its fault-injection
//! documentation (`Documentation/fault-injection/fault-injection.rst`)
//! requires that an injectable function change no state before its first
//! error return; `fail-rs`'s `return` action "will immediately return from
//! the function"; Go's `testing/iotest` readers return their error without
//! calling the reader they wrap; Envoy's abort answers without calling
//! upstream (`fault_filter.cc`). The cover's fault is not in place of the
//! real call: the real cover marks itself when it fails, so that no later
//! stand uses a frame kept before the failure, and skipping it would show
//! a stand the product never sends. The cover wrapper instead hands the
//! real cover an output of another size, which it refuses by its own check
//! before writing anything.
//!
//! What was asked and what fired is reported, as the kernel logs each
//! injection and Envoy counts the faults it injected apart from those it
//! selected and did not inject (`fault_filter.rst`).

use std::sync::atomic::{AtomicBool, Ordering};

use garim_core::{Recovery, Stage, StageError};

/// What is injected at one frame of a detector or landmark stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    /// The stage returns this recovery instead of running.
    Error(Recovery),
    /// The stage panics.
    Panic,
}

/// The faults asked by the command line, each stage's sorted by frame.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FaultPlan {
    pub(crate) detect: Vec<(u16, Fault)>,
    pub(crate) landmarks: Vec<(u16, Fault)>,
    pub(crate) cover: Vec<u16>,
}

impl FaultPlan {
    /// Whether any fault flag was given.
    pub(crate) fn given(&self) -> bool {
        !(self.detect.is_empty() && self.landmarks.is_empty() && self.cover.is_empty())
    }
}

/// The detector's error for a failed run, as `garim-vision`'s detector
/// returns it (`yunet.rs`, `detect_error`): stage `Detect`, `Retry` for a
/// failed run, `Restart` once it is broken.
pub(crate) fn detect_error(recovery: Recovery) -> StageError {
    StageError {
        stage: Stage::Detect,
        recovery,
    }
}

/// The landmarker's error for a failed run, as `garim-vision`'s landmarker
/// returns it (`landmarks.rs`, `pose_error`): stage `Pose`, `Retry` for a
/// failed run, `Restart` once it is broken.
pub(crate) fn landmark_error(recovery: Recovery) -> StageError {
    StageError {
        stage: Stage::Pose,
        recovery,
    }
}

/// What the cover wrapper returns when the real cover did not refuse the
/// output it was handed, or no such output could be made: a frame-level
/// render error, so the pipeline still refills the frame neutral. The run
/// is then not valid (`refusal failed`).
pub(crate) const REFUSAL_FAILED: StageError = StageError {
    stage: Stage::Render,
    recovery: Recovery::Retry,
};

/// One stage's faults, sorted by frame, each with a flag set when it fired.
pub(crate) struct FaultTable<F> {
    entries: Vec<(u16, F, AtomicBool)>,
}

impl<F: Copy> FaultTable<F> {
    /// The table of `sorted`, sorted by frame with each frame once.
    pub(crate) fn new(sorted: &[(u16, F)]) -> Self {
        // `fire` finds a frame by binary search; `args.rs` sorts each list
        // and refuses a frame named twice.
        debug_assert!(
            sorted.windows(2).all(|pair| pair[0].0 < pair[1].0),
            "fault frames must be strictly increasing"
        );
        let entries = sorted
            .iter()
            .map(|&(frame, fault)| (frame, fault, AtomicBool::new(false)))
            .collect();
        FaultTable { entries }
    }

    /// The fault asked for `frame`, marked fired, the first time only;
    /// `None` for a frame not named, an unreadable index (`None`), or a
    /// fault that already fired. No allocation, no lock.
    pub(crate) fn fire(&self, frame: Option<u16>) -> Option<F> {
        let at = self
            .entries
            .binary_search_by_key(&frame?, |entry| entry.0)
            .ok()?;
        let (_, fault, fired) = self.entries.get(at)?;
        (!fired.swap(true, Ordering::Relaxed)).then_some(*fault)
    }

    /// The fault named for `frame`, if it fired.
    pub(crate) fn fired_on(&self, frame: u16) -> Option<F> {
        let at = self
            .entries
            .binary_search_by_key(&frame, |entry| entry.0)
            .ok()?;
        let (_, fault, fired) = self.entries.get(at)?;
        fired.load(Ordering::Relaxed).then_some(*fault)
    }

    /// How many faults `pick` chooses were asked, and how many of them
    /// fired.
    pub(crate) fn counts(&self, pick: impl Fn(F) -> bool) -> (usize, usize) {
        let picked = self.entries.iter().filter(|entry| pick(entry.1));
        picked.fold((0, 0), |(asked, fired), entry| {
            (
                asked + 1,
                fired + usize::from(entry.2.load(Ordering::Relaxed)),
            )
        })
    }

    /// The frames asked whose fault did not fire, in order; called after
    /// the run only.
    pub(crate) fn not_delivered(&self) -> Vec<u16> {
        let unfired = self
            .entries
            .iter()
            .filter(|entry| !entry.2.load(Ordering::Relaxed));
        unfired.map(|entry| entry.0).collect()
    }
}

/// The three stages' tables.
pub(crate) struct Faults {
    pub(crate) detect: FaultTable<Fault>,
    pub(crate) landmarks: FaultTable<Fault>,
    pub(crate) cover: FaultTable<()>,
}

/// The bits of one frame's fired faults, in the frame line's order.
pub(crate) const DETECT_ERROR: u8 = 1;
pub(crate) const DETECT_PANIC: u8 = 2;
pub(crate) const LANDMARK_ERROR: u8 = 4;
pub(crate) const LANDMARK_PANIC: u8 = 8;
pub(crate) const COVER_ERROR: u8 = 16;

/// The fixed word of each bit, in that order.
pub(crate) const FAULT_WORDS: [(u8, &str); 5] = [
    (DETECT_ERROR, "detect-error"),
    (DETECT_PANIC, "detect-panic"),
    (LANDMARK_ERROR, "landmark-error"),
    (LANDMARK_PANIC, "landmark-panic"),
    (COVER_ERROR, "cover-error"),
];

fn is_error(fault: Fault) -> bool {
    matches!(fault, Fault::Error(_))
}

fn is_panic(fault: Fault) -> bool {
    fault == Fault::Panic
}

/// The faults that fired among the counted failures, for the verdict, the
/// landmark warning and the not-returned note.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Injected {
    pub(crate) detect_panics: u64,
    pub(crate) landmark_errors: u64,
    pub(crate) landmark_panics: u64,
}

impl Injected {
    /// The landmark runs that failed on purpose.
    pub(crate) fn landmark_failures(&self) -> u64 {
        self.landmark_errors + self.landmark_panics
    }
}

/// What the faults did, copied once after the run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FaultReport {
    /// Whether any fault flag was given.
    pub(crate) given: bool,
    /// Asked and fired: detect errors, detect panics, landmark errors,
    /// landmark panics, cover errors.
    pub(crate) kinds: [(usize, usize); 5],
    /// The frames asked and not fired: detect, landmarks, cover.
    pub(crate) not_delivered: [Vec<u16>; 3],
    /// The bits of the faults that fired, by clip frame.
    pub(crate) by_frame: Vec<u8>,
}

impl Faults {
    pub(crate) fn new(plan: &FaultPlan) -> Faults {
        let cover: Vec<(u16, ())> = plan.cover.iter().map(|&frame| (frame, ())).collect();
        Faults {
            detect: FaultTable::new(&plan.detect),
            landmarks: FaultTable::new(&plan.landmarks),
            cover: FaultTable::new(&cover),
        }
    }

    /// Whether any fault was asked.
    pub(crate) fn given(&self) -> bool {
        !(self.detect.entries.is_empty()
            && self.landmarks.entries.is_empty()
            && self.cover.entries.is_empty())
    }

    /// The faults that fired, as counts.
    pub(crate) fn injected(&self) -> Injected {
        let fired = |counts: (usize, usize)| counts.1 as u64;
        Injected {
            detect_panics: fired(self.detect.counts(is_panic)),
            landmark_errors: fired(self.landmarks.counts(is_error)),
            landmark_panics: fired(self.landmarks.counts(is_panic)),
        }
    }

    /// The report of a clip of `frames` frames; after the run only.
    pub(crate) fn report(&self, frames: usize) -> FaultReport {
        FaultReport {
            given: self.given(),
            kinds: [
                self.detect.counts(is_error),
                self.detect.counts(is_panic),
                self.landmarks.counts(is_error),
                self.landmarks.counts(is_panic),
                self.cover.counts(|()| true),
            ],
            not_delivered: [
                self.detect.not_delivered(),
                self.landmarks.not_delivered(),
                self.cover.not_delivered(),
            ],
            by_frame: (0..frames).map(|frame| self.fired_bits(frame)).collect(),
        }
    }

    /// The bits of the faults that fired on clip frame `frame`.
    fn fired_bits(&self, frame: usize) -> u8 {
        let Ok(frame) = u16::try_from(frame) else {
            return 0;
        };
        let bit = |fault: Option<Fault>, error, panic| match fault {
            Some(Fault::Error(_)) => error,
            Some(Fault::Panic) => panic,
            None => 0,
        };
        bit(self.detect.fired_on(frame), DETECT_ERROR, DETECT_PANIC)
            | bit(
                self.landmarks.fired_on(frame),
                LANDMARK_ERROR,
                LANDMARK_PANIC,
            )
            | self.cover.fired_on(frame).map_or(0, |()| COVER_ERROR)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use garim_core::{Recovery, Stage, StageError};

    use super::*;

    const RETRY: Fault = Fault::Error(Recovery::Retry);

    #[test]
    fn a_fault_fires_once_on_its_frame_and_is_marked() {
        let table = FaultTable::new(&[(3, RETRY), (9, Fault::Panic)]);
        assert_eq!(table.counts(|_| true), (2, 0));
        assert_eq!(table.fire(Some(9)), Some(Fault::Panic));
        // A second call on the same frame (a frame put to the stage twice)
        // fires nothing.
        assert_eq!(table.fire(Some(9)), None);
        assert_eq!(table.counts(|_| true), (2, 1));
        assert_eq!(table.counts(|fault| fault == Fault::Panic), (1, 1));
        assert_eq!(table.fired_on(9), Some(Fault::Panic));
        assert_eq!(table.fired_on(3), None);
    }

    #[test]
    fn a_frame_not_named_and_an_unreadable_index_fire_nothing() {
        let table = FaultTable::new(&[(3, RETRY)]);
        assert_eq!(table.fire(Some(4)), None);
        assert_eq!(table.fire(None), None);
        assert_eq!(table.counts(|_| true), (1, 0));
        let empty: FaultTable<()> = FaultTable::new(&[]);
        assert_eq!(empty.fire(Some(0)), None);
    }

    #[test]
    fn the_frames_asked_and_not_fired_are_listed_in_order() {
        let table = FaultTable::new(&[(2, ()), (5, ()), (7, ()), (11, ())]);
        assert_eq!(table.fire(Some(5)), Some(()));
        assert_eq!(table.not_delivered(), [2, 7, 11]);
    }

    #[test]
    fn the_table_and_its_fired_flags_survive_a_clone_of_the_arc() {
        let faults = Arc::new(Faults::new(&FaultPlan {
            detect: vec![(4, RETRY)],
            landmarks: vec![(4, Fault::Panic)],
            cover: vec![4],
        }));
        let other = Arc::clone(&faults);
        assert_eq!(other.detect.fire(Some(4)), Some(RETRY));
        assert_eq!(faults.detect.fire(Some(4)), None);
        assert_eq!(faults.detect.counts(|_| true), (1, 1));
    }

    #[test]
    fn the_injected_errors_are_the_products_own() {
        let restart = |stage| StageError {
            stage,
            recovery: Recovery::Restart,
        };
        assert_eq!(detect_error(Recovery::Restart), restart(Stage::Detect));
        assert_eq!(landmark_error(Recovery::Restart), restart(Stage::Pose));
        assert_eq!(detect_error(Recovery::Retry).recovery, Recovery::Retry);
        assert_eq!(REFUSAL_FAILED.stage, Stage::Render);
        assert_eq!(REFUSAL_FAILED.recovery, Recovery::Retry);
    }

    #[test]
    fn the_report_counts_each_kind_and_marks_the_frames_it_fired_on() {
        let faults = Faults::new(&FaultPlan {
            detect: vec![(1, RETRY), (2, Fault::Panic)],
            landmarks: vec![(2, Fault::Error(Recovery::Restart)), (3, Fault::Panic)],
            cover: vec![3, 4],
        });
        assert!(faults.given());
        faults.detect.fire(Some(2));
        faults.landmarks.fire(Some(2));
        faults.landmarks.fire(Some(3));
        faults.cover.fire(Some(3));
        let report = faults.report(6);
        assert_eq!(report.kinds, [(1, 0), (1, 1), (1, 1), (1, 1), (2, 1)]);
        assert_eq!(report.not_delivered, [vec![1], vec![], vec![4]]);
        assert_eq!(
            report.by_frame,
            [
                0,
                0,
                DETECT_PANIC | LANDMARK_ERROR,
                LANDMARK_PANIC | COVER_ERROR,
                0,
                0
            ]
        );
        assert_eq!(
            faults.injected(),
            Injected {
                detect_panics: 1,
                landmark_errors: 1,
                landmark_panics: 1,
            }
        );
        assert!(!Faults::new(&FaultPlan::default()).given());
    }
}
